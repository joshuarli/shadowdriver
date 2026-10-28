"""URL ⇄ filesystem contract at the heart of grab.

Every reference grab meets — a page link, a stylesheet, an image, a font — is
funnelled through :func:`normalize` so that two different-looking URLs that
point at the same resource collapse to one canonical key. A bare www prefix is
removed only for hosts such as www.example.com. :func:`local_path` then maps
that canonical URL to a deterministic path on disk, and :func:`rel` turns two
such paths into the relative link that goes back into the rewritten HTML or CSS.

This module is pure: no network, no filesystem, no clock.

Port notes
----------

The Rust implementation is the behavioral oracle (``src/urlx.rs``). Its URL
handling comes from the ``url`` crate, which implements the WHATWG URL
standard; the Python standard library has no equivalent, so :class:`Url` below
implements the subset the port needs (scheme/host/port/path/query/fragment
parsing, percent-encoding, dot-segment removal, relative resolution) together
with the input preprocessing and ``file:`` handling the WHATWG parser applies.
Where the Rust code returns ``Result<_, String>`` this module raises
:class:`UrlxError`.

The host parser follows the crate step for step — percent-decode, UTS-46 with
the WHATWG deny list, then the "ends in a number" IPv4 rule — because a host is
what a mirror directory, a seen key and a scope decision are all named after.
:func:`_to_ascii` and its neighbours below are that path; the ``idna`` package
supplies the UTS-46 mapping and the contextual rules, and the differences from
its own higher-level API are spelled out at :func:`_check_uts46_validity`.

Two divergences from the crate remain:

* IPv6 literals are re-serialized with :mod:`ipaddress` (RFC 5952 form) instead
  of the crate's own serializer; canonical literals round-trip identically, and
  zone identifiers (``%25eth0``) may be normalized differently.
* An *opaque* host — one on a non-special scheme, which ``normalize`` refuses
  anyway — still goes through the port's own lowercasing and stdlib IDNA, where
  the crate only validates its characters and percent-encodes controls.
"""

from __future__ import annotations

import enum
import hashlib
import ipaddress
import re
from dataclasses import dataclass, replace
from typing import Final, Self

import idna
from idna import idnadata, intranges_contain

from grab import whitespace

# The ported `pub` surface of src/urlx.rs, kept in one place so callers can see
# what is contract and what is a private helper (the leading-underscore names).
__all__ = [
    "DEFAULT_RESERVED",
    "PAGE_DISALLOW",
    "Kind",
    "ScopeConfig",
    "Subdomains",
    "SubdomainsAll",
    "SubdomainsNone",
    "SubdomainsSome",
    "TraversalDirection",
    "Url",
    "UrlxError",
    "binary_exts",
    "blacklisted_asset",
    "canonicalize",
    "dir",
    "disallowed_page",
    "ext",
    "in_scope",
    "is_shopify_checkout_web",
    "is_tracking_subdomain",
    "key",
    "likely_page",
    "local_path",
    "mime_to_ext",
    "normalize",
    "original_image",
    "parse_seed",
    "rel",
    "same_registrable_domain",
    "same_site",
    "substack_archive_page",
    "traversal_direction",
]

# --------------------------------------------------------------------------
# Errors
# --------------------------------------------------------------------------


class UrlxError(ValueError):
    """A URL grab cannot crawl or download.

    This is the port of the Rust ``Result<_, String>`` error channel: an empty
    or fragment-only reference, a non-http(s) scheme, or a parse failure.
    Callers that wrote ``normalize(...).ok()`` should catch ``UrlxError``
    (which is a ``ValueError``); such references are ordinary crawl input, not
    bugs.
    """


# --------------------------------------------------------------------------
# URL value type (port of ``url::Url``)
# --------------------------------------------------------------------------

# Schemes the WHATWG standard treats as "special": they get an authority, `/`
# and `\` are equivalent, and hosts are IDNA-encoded.
_SPECIAL_SCHEMES: Final[frozenset[str]] = frozenset({"http", "https", "ws", "wss", "ftp", "file"})

# Default ports are omitted from the serialized form, exactly as the WHATWG
# serializer does, so ``https://example.com:443/x`` and ``https://example.com/x``
# are the same value.
_DEFAULT_PORTS: Final[dict[str, int]] = {"http": 80, "https": 443, "ws": 80, "wss": 443, "ftp": 21}

_SCHEME_RE: Final[re.Pattern[str]] = re.compile(r"[A-Za-z][A-Za-z0-9+\-.]*:")

# WHY: these are the WHATWG "forbidden host code points" for special schemes
# and the smaller set an opaque host rejects. Hosts carrying them are parse
# failures rather than merely odd.
_FORBIDDEN_HOST_CHARS: Final[frozenset[str]] = frozenset("\x00\t\n\r #/:<>?@[\\]^|")
_FORBIDDEN_OPAQUE_HOST_CHARS: Final[frozenset[str]] = frozenset("/\\?#@:")

# WHATWG percent-encode sets, as byte sets. ASCII bytes present in a set are
# emitted as ``%XX``; every byte at or above 0x80 is in the C0 set, so non-ASCII
# text is UTF-8 percent-encoded.
_C0_CONTROL_SET: Final[frozenset[int]] = frozenset(
    [*range(0x20), *range(0x7F, 0x100)]
)
_QUERY_SET: Final[frozenset[int]] = _C0_CONTROL_SET | frozenset(b' "#<>')
_SPECIAL_QUERY_SET: Final[frozenset[int]] = _QUERY_SET | frozenset(b"'")
_FRAGMENT_SET: Final[frozenset[int]] = _C0_CONTROL_SET | frozenset(b' "<>`')
_PATH_SET: Final[frozenset[int]] = _QUERY_SET | frozenset(b"?`{}")
_USERINFO_SET: Final[frozenset[int]] = _PATH_SET | frozenset(b"/:;=@[\\]^|")

_HEX_DIGITS: Final[str] = "0123456789ABCDEF"

# WHATWG input preprocessing: C0 controls and space are trimmed from both ends
# and ASCII tab/newline are dropped wherever they appear. Browsers and the Rust
# `url` crate both do this, so a URL copy-pasted with a wrapped line parses the
# same as the unwrapped one.
_C0_OR_SPACE: Final[str] = "".join(chr(c) for c in range(0x21))
_URL_DROPPED: Final[frozenset[str]] = frozenset("\t\n\r")

#: What `url` 2.5.8 denies while running UTS-46: `AsciiDenyList::URL`, which is
#: the WHATWG forbidden-domain code points plus the glyphless ASCII set (space
#: and every control, including DEL) that `deny_glyphless` adds.
_URL_DENIED_HOST_CHARS: Final[frozenset[str]] = frozenset(
    "%#/:<>?@[\\]^|"
) | frozenset(chr(code) for code in range(0x21)) | frozenset("\x7f")


def _preprocess_url(s: str) -> str:
    """Apply WHATWG input preprocessing to a raw URL string."""
    s = s.strip(_C0_OR_SPACE)
    if any(ch in _URL_DROPPED for ch in s):
        for ch in _URL_DROPPED:
            s = s.replace(ch, "")
    return s

# WHATWG dot-segment recognition, ASCII case-insensitive.
_SINGLE_DOT_SEGMENTS: Final[frozenset[str]] = frozenset({".", "%2e"})
_DOUBLE_DOT_SEGMENTS: Final[frozenset[str]] = frozenset({"..", ".%2e", "%2e.", "%2e%2e"})


def _percent_encode(text: str, encode_set: frozenset[int]) -> str:
    """Percent-encode the bytes of ``text`` that ``encode_set`` marks unsafe."""
    return "".join(
        f"%{byte:02X}" if byte in encode_set else chr(byte) for byte in text.encode("utf-8")
    )


def _parse_host(raw: str, scheme: str) -> str:
    """Validate and normalize an authority host, returning its serialization."""
    if raw == "":
        return ""
    if raw.startswith("["):
        end = raw.rfind("]")
        if end < 0:
            raise UrlxError(f"invalid IPv6 host: {raw!r}")
        try:
            address = ipaddress.IPv6Address(raw[1:end])
        except ValueError as exc:
            raise UrlxError(f"invalid IPv6 host: {raw!r}") from exc
        return f"[{address.compressed}]"
    forbidden = _FORBIDDEN_HOST_CHARS if scheme in _SPECIAL_SCHEMES else _FORBIDDEN_OPAQUE_HOST_CHARS
    if any(ch in forbidden for ch in raw):
        raise UrlxError(f"invalid host: {raw!r}")
    if scheme not in _SPECIAL_SCHEMES:
        # The crate's opaque-host parser neither decodes, lower-cases nor
        # IDNA-processes; it validates the characters and percent-encodes
        # controls. Kept as the Rust `urlx.rs` leaves it.
        host = raw.lower()
        if not host.isascii():
            try:
                host = host.encode("idna").decode("ascii")
            except UnicodeError:
                pass
        return host
    host = _to_ascii(_percent_decode_host(raw))
    if host == "":
        raise UrlxError(f"empty host: {raw!r}")
    if _ends_in_a_number(host):
        return str(_parse_ipv4addr(host))
    return host


def _percent_decode_host(raw: str) -> str:
    """Percent-decode a host, as the URL parser does before UTS-46.

    An escape that is not two hex digits stays literal (``percent_decode``
    does not fail on those); the decoded bytes must be valid UTF-8.
    """
    if "%" not in raw:
        return raw
    data = raw.encode("utf-8")
    out = bytearray()
    index = 0
    while index < len(data):
        byte = data[index]
        if (
            byte == 0x25
            and index + 2 < len(data)
            and _is_hex_digit(data[index + 1])
            and _is_hex_digit(data[index + 2])
        ):
            out.append(int(data[index + 1 : index + 3], 16))
            index += 3
            continue
        out.append(byte)
        index += 1
    try:
        return out.decode("utf-8")
    except UnicodeDecodeError as error:
        raise UrlxError(f"invalid host encoding: {raw!r}") from error


def _is_hex_digit(byte: int) -> bool:
    return 0x30 <= byte <= 0x39 or 0x41 <= byte <= 0x46 or 0x61 <= byte <= 0x66


def _to_ascii(host: str) -> str:
    """UTS-46 to ASCII with the URL profile (``url`` 2.5.8's host parser).

    The crate calls ``idna::domain_to_ascii_from_cow(_, AsciiDenyList::URL)``:
    UTS-46 mapping — non-transitional, hyphens unrestricted, no DNS length
    check — with the WHATWG forbidden-domain code points denied. That is what
    makes ``faß.de`` the registered domain ``xn--fa-hia.de``; the stdlib IDNA2003
    codec this used to call gave ``fass.de``, a different domain entirely.
    """
    try:
        mapped = idna.uts46_remap(host, std3_rules=False, transitional=False)
    except idna.IDNAError as error:
        raise UrlxError(f"invalid international domain name: {host!r}") from error
    return ".".join(_to_ascii_label(label) for label in mapped.split("."))


def _to_ascii_label(label: str) -> str:
    """One label of :func:`_to_ascii`."""
    if label == "":
        # Empty labels survive: the profile ignores DNS length.
        return ""
    if any(ch in _URL_DENIED_HOST_CHARS for ch in label):
        raise UrlxError(f"invalid international domain name: {label!r}")
    if label.isascii():
        if label.startswith("xn--"):
            _check_ace_label(label)
        return label
    _check_uts46_validity(label)
    return "xn--" + label.encode("punycode").decode("ascii")


def _check_ace_label(label: str) -> None:
    """Validate an ``xn--`` label: it must decode and re-encode unchanged."""
    try:
        decoded = label[len("xn--") :].encode("ascii").decode("punycode")
    except (UnicodeError, ValueError) as error:
        raise UrlxError(f"invalid A-label: {label!r}") from error
    if decoded == "" or f"xn--{decoded.encode('punycode').decode('ascii')}" != label:
        raise UrlxError(f"invalid A-label: {label!r}")
    # The decoded text is what UTS-46 validates, so it has to survive the
    # mapping unchanged and to contain no denied or disallowed code point
    # (`xn--a` decodes to U+0080, which is disallowed).
    _check_uts46_validity(decoded)
    try:
        if idna.uts46_remap(decoded, std3_rules=False, transitional=False) != decoded:
            raise UrlxError(f"invalid A-label: {label!r}")
    except idna.IDNAError as error:
        raise UrlxError(f"invalid A-label: {label!r}") from error


def _check_uts46_validity(label: str) -> None:
    """The UTS-46 validity criteria, minus the two the URL profile relaxes.

    Hyphen placement and IDNA2008's ``PVALID`` set are not what the crate
    enforces (``Hyphens::Allow``, and the WHATWG deny list instead of STD3), so
    they are left out. The bidi rule, the CONTEXTJ/CONTEXTO contexts and the
    leading-combining-mark rule are all enforced — checked here one by one
    rather than through :func:`idna.check_label`, which stops at the first
    disallowed code point and would mask a joiner after it.
    """
    try:
        idna.check_nfc(label)
        idna.check_initial_combiner(label)
        for position, character in enumerate(label):
            codepoint = ord(character)
            if intranges_contain(codepoint, idnadata.codepoint_classes["CONTEXTJ"]):
                if not _valid_joiner(label, position):
                    raise UrlxError(f"invalid joiner in {label!r}")
            elif intranges_contain(codepoint, idnadata.codepoint_classes["CONTEXTO"]) and not (
                idna.valid_contexto(label, position)
            ):
                raise UrlxError(f"invalid contextual code point in {label!r}")
        idna.check_bidi(label)
    except idna.IDNAError as error:
        raise UrlxError(f"invalid international domain name: {label!r}") from error


def _valid_joiner(label: str, position: int) -> bool:
    """``valid_contextj``; a joiner next to an unassigned code point is invalid."""
    try:
        return idna.valid_contextj(label, position)
    except ValueError:
        return False


def _ends_in_a_number(host: str) -> bool:
    """``ends_in_a_number``: whether the last (or last non-empty) part is a number."""
    parts = host.rsplit(".")
    last = parts[-1]
    if last == "":
        if len(parts) < 2:
            return False
        last = parts[-2]
    if last != "" and last.isascii() and last.isdigit():
        return True
    return _parse_ipv4_number(last)[0]


def _parse_ipv4_number(part: str) -> tuple[bool, int | None]:
    """``parse_ipv4number`` as ``(is_a_number, value)``.

    ``value`` is ``None`` when the number is well formed but overflows a
    ``u32`` — the Rust distinguishes that from "not a number" (``Ok(None)``
    against ``Err(())``), and so does the host parser: an overflowing part
    still makes the host *end in a number*, and then fails to parse as IPv4.
    """
    if part == "":
        return (False, None)
    radix = 10
    if part[:2] in ("0x", "0X"):
        part = part[2:]
        radix = 16
    elif len(part) >= 2 and part.startswith("0"):
        part = part[1:]
        radix = 8
    if part == "":
        return (True, 0)
    digits = {8: "01234567", 10: "0123456789", 16: "0123456789abcdefABCDEF"}[radix]
    if any(ch not in digits for ch in part):
        return (False, None)
    value = int(part, radix)
    return (True, value if value <= 0xFFFFFFFF else None)


def _parse_ipv4addr(host: str) -> ipaddress.IPv4Address:
    """``parse_ipv4addr``: the host as an IPv4 address, or a parse failure.

    ``127.1`` is ``127.0.0.1`` and ``2130706433`` is the same address; a host
    that ends in a number but is not one (``1.2.3.4.5``, ``256.1.1.1``) is a
    parse failure rather than a domain.
    """
    parts = host.split(".")
    if parts and parts[-1] == "":
        parts.pop()
    if len(parts) > 4:
        raise UrlxError(f"invalid IPv4 address: {host!r}")
    numbers: list[int] = []
    for part in parts:
        is_number, number = _parse_ipv4_number(part)
        if not is_number or number is None:
            raise UrlxError(f"invalid IPv4 address: {host!r}")
        numbers.append(number)
    last = numbers.pop()
    if last > 0xFFFFFFFF >> (8 * len(numbers)):
        raise UrlxError(f"invalid IPv4 address: {host!r}")
    if any(number > 255 for number in numbers):
        raise UrlxError(f"invalid IPv4 address: {host!r}")
    value = last
    for index, number in enumerate(numbers):
        value += number << (8 * (3 - index))
    return ipaddress.IPv4Address(value)


def _parse_port(raw: str, scheme: str) -> int | None:
    """Parse an authority port, dropping it when it is the scheme default."""
    if raw == "":
        return None
    if not (raw.isascii() and raw.isdigit()):
        raise UrlxError(f"invalid port: {raw!r}")
    port = int(raw)
    if port > 0xFFFF:
        raise UrlxError(f"invalid port: {raw!r}")
    if port == _DEFAULT_PORTS.get(scheme):
        return None
    return port


def _encode_userinfo(raw: str) -> str | None:
    """Encode a raw ``user:pass`` userinfo, or ``None`` when it is empty.

    The last ``@`` in the authority starts the userinfo, so any earlier ``@`` is
    part of it and gets encoded. WHATWG then splits the userinfo at the *first*
    ``:`` into username and password and runs both through the userinfo
    percent-encode set — which is why only the separating colon survives
    literally (``u:p:q`` becomes ``u:p%3Aq``). An empty username and password
    vanish from the serialization instead of leaving a bare ``@``.
    """
    username, sep, password = raw.partition(":")
    username = _percent_encode(username, _USERINFO_SET)
    if sep == "":
        return username or None
    password = _percent_encode(password, _USERINFO_SET)
    if password == "":
        return username or None
    return f"{username}:{password}"


def _parse_authority(authority: str, scheme: str) -> tuple[str | None, str, int | None]:
    """Split a URL authority into ``(userinfo, host, port)``."""
    userinfo: str | None = None
    at = authority.rfind("@")
    if at >= 0:
        userinfo = _encode_userinfo(authority[:at])
        authority = authority[at + 1 :]
    host_raw = authority
    port_raw = ""
    if authority.startswith("["):
        end = authority.rfind("]")
        if end < 0:
            raise UrlxError(f"invalid IPv6 host: {authority!r}")
        host_raw = authority[: end + 1]
        remainder = authority[end + 1 :]
        if remainder.startswith(":"):
            port_raw = remainder[1:]
        elif remainder != "":
            raise UrlxError(f"invalid host: {authority!r}")
    elif ":" in authority:
        host_raw, _, port_raw = authority.partition(":")
    return userinfo, _parse_host(host_raw, scheme), _parse_port(port_raw, scheme)


def _split_authority(body: str) -> tuple[str, str]:
    """Split authority text from the path/query/fragment tail."""
    for i, ch in enumerate(body):
        if ch in "/?#":
            return body[:i], body[i:]
    return body, ""


def _replace_backslashes(text: str) -> str:
    """``\\`` → ``/`` before the query or fragment, which are taken verbatim.

    A backslash separates path segments for special schemes, but WHATWG stops
    treating it as a separator once the query begins: a query parameter holding
    a Windows path is part of the URL's identity, and rewriting it to ``/``
    gives the same reference a different key, mirror filename and seen row.
    """
    cut = len(text)
    for marker in ("?", "#"):
        at = text.find(marker)
        if at >= 0:
            cut = min(cut, at)
    return text[:cut].replace("\\", "/") + text[cut:]


def _split_tail(tail: str) -> tuple[str, str | None, str | None]:
    """Split a path/query/fragment tail; ``?`` and ``#`` end the path."""
    fragment: str | None = None
    hash_at = tail.find("#")
    if hash_at >= 0:
        tail, fragment = tail[:hash_at], tail[hash_at + 1 :]
    query: str | None = None
    query_at = tail.find("?")
    if query_at >= 0:
        tail, query = tail[:query_at], tail[query_at + 1 :]
    return tail, query, fragment


def _encode_path(raw: str) -> str:
    """Percent-encode a path and resolve its ``.``/``..`` segments.

    WHATWG's path state resolves dot segments as it goes and, when a dot
    segment ends the path rather than being followed by ``/``, leaves the empty
    segment that the separator would have produced. That empty segment is what
    keeps ``/a/.`` and ``/a/b/..`` the directory URLs ``/a/`` rather than the
    file URLs ``/a`` — a distinction :func:`local_path` turns into ``index.html``
    under the right directory.
    """
    absolute = raw.startswith("/")
    segments = raw.split("/")
    if absolute:
        segments = segments[1:]
    out: list[str] = []
    last = len(segments) - 1
    for i, segment in enumerate(segments):
        lowered = segment.lower()
        if lowered in _SINGLE_DOT_SEGMENTS:
            if i == last:
                out.append("")
            continue
        if lowered in _DOUBLE_DOT_SEGMENTS:
            if out:
                out.pop()
            if i == last:
                out.append("")
            continue
        out.append(_percent_encode(segment, _PATH_SET))
    body = "/".join(out)
    return f"/{body}" if absolute else body


def _encode_optional(text: str | None, encode_set: frozenset[int]) -> str | None:
    if text is None:
        return None
    return _percent_encode(text, encode_set)


@dataclass(frozen=True, slots=True)
class Url:
    """An absolute URL, mirroring the parts of ``url::Url`` grab relies on.

    Field names map to the Rust accessors grab calls: :attr:`scheme` is
    ``scheme()``, :attr:`host` is ``host_str()``, :attr:`port` is ``port()``,
    :attr:`path` is ``path()``, :attr:`query` is ``query()`` and
    :attr:`fragment` is ``fragment()``. :attr:`userinfo` carries the
    ``user:pass@`` prefix verbatim (Rust's ``username()``/``password()`` pair).

    Values produced by :meth:`parse` are already normalized the way the WHATWG
    parser normalizes: scheme and host lowercased, default port dropped, path
    dot segments resolved, and unsafe bytes percent-encoded. ``host`` is
    ``None`` when the URL has none: opaque schemes such as ``data:``, and
    host-less ``file:`` URLs such as ``file:///etc/passwd``, which still
    serialize an authority (``file://``).
    """

    scheme: str
    host: str | None
    port: int | None
    path: str
    query: str | None
    fragment: str | None
    userinfo: str | None = None

    @classmethod
    def parse(cls, s: str) -> Self:
        """Parse an absolute URL. Raises :class:`UrlxError` if it has no scheme.

        Input is preprocessed the way the WHATWG parser preprocesses it (see
        :func:`_preprocess_url`), and the result is normalized: scheme and host
        lowercased, default port dropped, path dot segments resolved, and unsafe
        bytes percent-encoded.
        """
        s = _preprocess_url(s)
        match = _SCHEME_RE.match(s)
        if match is None:
            raise UrlxError(f"relative URL without a base: {s!r}")
        scheme = match.group()[:-1].lower()
        rest = s[match.end() :]
        if scheme == "file":
            return cls._parse_file(rest)
        if scheme in _SPECIAL_SCHEMES:
            # `/` and `\` are interchangeable for special schemes, and any run
            # of slashes after the scheme introduces the authority.
            body = _replace_backslashes(rest).lstrip("/")
            authority, tail = _split_authority(body)
            userinfo, host, port = _parse_authority(authority, scheme)
            if host == "":
                raise UrlxError(f"empty host: {s!r}")
            raw_path, query, fragment = _split_tail(tail)
            path = _encode_path(raw_path) or "/"
            return cls(
                scheme=scheme,
                host=host,
                port=port,
                path=path,
                query=_encode_optional(query, _SPECIAL_QUERY_SET),
                fragment=_encode_optional(fragment, _FRAGMENT_SET),
                userinfo=userinfo,
            )
        if rest.startswith("//"):
            authority, tail = _split_authority(rest[2:])
            userinfo, host, port = _parse_authority(authority, scheme)
            raw_path, query, fragment = _split_tail(tail)
            return cls(
                scheme=scheme,
                host=host,
                port=port,
                path=_encode_path(raw_path),
                query=_encode_optional(query, _QUERY_SET),
                fragment=_encode_optional(fragment, _FRAGMENT_SET),
                userinfo=userinfo,
            )
        # Opaque path (mailto:, data:, …): everything after the scheme is path.
        raw_path, query, fragment = _split_tail(rest)
        return cls(
            scheme=scheme,
            host=None,
            port=None,
            path=_percent_encode(raw_path, _C0_CONTROL_SET),
            query=_encode_optional(query, _QUERY_SET),
            fragment=_encode_optional(fragment, _FRAGMENT_SET),
        )

    @classmethod
    def _parse_file(cls, rest: str) -> Self:
        """Parse a ``file:`` URL, whose authority is optional and whose path is
        always absolute.

        ``file://host/p`` carries a host; ``file:///p``, ``file:/p`` and
        ``file:p`` do not, and a literal ``localhost`` host is dropped — the
        WHATWG parser drops it too. An empty host is legal here, which is why
        ``file:///etc/passwd`` round-trips instead of failing the way http(s)
        would; the URL still serializes its authority as ``file://``.

        A host-less ``file:`` URL has ``host is None``, so :func:`parse_seed`
        rejects it (``src/urlx.rs:63``) and :func:`normalize` rejects the scheme
        outright (``src/urlx.rs:106``), exactly as the Rust functions do. A
        Windows drive letter is left alone (``file:///c|/x`` stays ``c|``).
        """
        body = _replace_backslashes(rest)
        tail = body
        host: str | None = None
        if body.startswith("//"):
            authority, tail = _split_authority(body[2:])
            host = _parse_host(authority, "file") or None
            if host == "localhost":
                host = None
        raw_path, query, fragment = _split_tail(tail)
        if not raw_path.startswith("/"):
            raw_path = f"/{raw_path}"
        return cls(
            scheme="file",
            host=host,
            port=None,
            path=_encode_path(raw_path) or "/",
            query=_encode_optional(query, _SPECIAL_QUERY_SET),
            fragment=_encode_optional(fragment, _FRAGMENT_SET),
        )

    def authority(self) -> str:
        """The ``userinfo@host:port`` serialization (empty parts omitted)."""
        out = ""
        if self.userinfo is not None:
            out += f"{self.userinfo}@"
        if self.host is not None:
            out += self.host
        if self.port is not None:
            out += f":{self.port}"
        return out

    def __str__(self) -> str:
        out = f"{self.scheme}:"
        # Every `file:` URL serializes an authority — the empty host of
        # `file:///etc/passwd` is still written as `//` — while http(s) and the
        # opaque schemes write one only when they have a host.
        if self.host is not None or self.scheme == "file":
            out += f"//{self.authority()}"
        out += self.path
        if self.query is not None:
            out += f"?{self.query}"
        if self.fragment is not None:
            out += f"#{self.fragment}"
        return out


def _split_reference(reference: str) -> tuple[str, str | None, str | None]:
    """Split a reference into ``(path, query, fragment)``."""
    fragment: str | None = None
    hash_at = reference.find("#")
    if hash_at >= 0:
        reference, fragment = reference[:hash_at], reference[hash_at + 1 :]
    query: str | None = None
    query_at = reference.find("?")
    if query_at >= 0:
        reference, query = reference[:query_at], reference[query_at + 1 :]
    return reference, query, fragment


def _resolve(base: Url | None, reference: str) -> Url:
    """Resolve ``reference`` against ``base`` (RFC 3986 §5.3, as WHATWG does)."""
    match = _SCHEME_RE.match(reference)
    if match is not None:
        scheme = match.group()[:-1].lower()
        rest = reference[match.end() :]
        # WHATWG's special relative-or-authority rule: a reference repeating the
        # base's special scheme *without* `//` is not absolute, it is relative.
        # `https:/about` means "<base>/about", not a host named "about", and
        # `https:a/b` means "<base directory>/a/b". Read as absolute, grab
        # requests and mirrors a host the Rust never visits.
        if base is not None and base.scheme == scheme and not rest.startswith("//"):
            return _resolve(base, rest)
        return Url.parse(reference)
    if base is None:
        raise UrlxError(f"relative URL without a base: {reference!r}")
    raw_path, query, fragment = _split_reference(reference)
    if base.scheme in _SPECIAL_SCHEMES:
        raw_path = raw_path.replace("\\", "/")
    if raw_path.startswith("//"):
        target = f"{base.scheme}:{raw_path}"
    else:
        if raw_path.startswith("/"):
            merged = raw_path
        elif raw_path == "":
            merged = base.path
            if query is None:
                query = base.query
        else:
            slash = base.path.rfind("/")
            merged = (base.path[: slash + 1] if slash >= 0 else "/") + raw_path
        target = f"{base.scheme}://{base.authority()}{merged}"
    if query is not None:
        target += f"?{query}"
    if fragment is not None:
        target += f"#{fragment}"
    return Url.parse(target)


# --------------------------------------------------------------------------
# Classification and canonicalization
# --------------------------------------------------------------------------


class Kind(enum.Enum):
    """Distinguishes a crawlable page from a downloadable asset; the two map to
    different places on disk (pages mirror the URL path, assets live under the
    reserved prefix)."""

    PAGE = "page"
    ASSET = "asset"


# The directory under the mirror root where every asset and grab's own state
# live. Deliberately unlikely to collide with a real URL path segment.
DEFAULT_RESERVED: Final[str] = "_grab"


def binary_exts() -> frozenset[str]:
    """Extensions that, when seen on an ``<a href>``, mean the link points at a
    file to download rather than a page to render."""
    return _BINARY_EXTS


_BINARY_EXTS: Final[frozenset[str]] = frozenset(
    {
        ".pdf",
        ".zip",
        ".gz",
        ".tar",
        ".tgz",
        ".rar",
        ".7z",
        ".dmg",
        ".exe",
        ".msi",
        ".png",
        ".jpg",
        ".jpeg",
        ".gif",
        ".webp",
        ".svg",
        ".ico",
        ".bmp",
        ".avif",
        ".mp3",
        ".mp4",
        ".webm",
        ".mov",
        ".avi",
        ".wav",
        ".ogg",
        ".flac",
        ".woff",
        ".woff2",
        ".ttf",
        ".otf",
        ".eot",
        ".css",
        ".js",
        ".json",
        ".xml",
        ".rss",
        ".doc",
        ".docx",
        ".xls",
        ".xlsx",
        ".ppt",
        ".pptx",
        ".csv",
        ".txt",
    }
)


def parse_seed(arg: str, sort_query: bool, strip_www: bool, http_only: bool) -> Url:
    """Turn a command-line argument like "example.com", "https://example.com/docs"
    or "http://ex.com" into a canonical absolute URL. A bare host (no scheme) is
    assumed to be https, or http when ``http_only`` is set."""
    s = whitespace.trim(arg)
    if s == "":
        raise UrlxError("empty seed")
    default_scheme = "http" if http_only else "https"
    if "://" not in s:
        s = f"{default_scheme}://{s}"
    try:
        u = Url.parse(s)
    except UrlxError as exc:
        raise UrlxError(f"parse seed {arg!r}: {exc}") from exc
    if u.host is None:
        raise UrlxError(f"seed {arg!r} has no host")
    return _canonical(u, root=True, sort_query=sort_query, strip_www=strip_www)


def normalize(base: Url | None, reference: str, sort_query: bool, strip_www: bool) -> Url:
    """Resolve ``reference`` against ``base`` and canonicalise the result.

    Raises :class:`UrlxError` for references grab cannot crawl or download:
    empty, fragment-only, or a non-http(s) scheme."""
    # WHATWG input preprocessing, before anything reads the scheme: a tab or
    # newline inside one (`java\tscript:`) is removed there, so it has to be
    # removed here too. Left in, the reference matches no scheme and resolves as
    # a relative path — grab would request and archive a URL the Rust refuses.
    ref = _preprocess_url(reference)
    if ref == "":
        raise UrlxError("empty reference")
    if ref.startswith("#"):
        raise UrlxError("fragment-only reference")
    low = ref.lower()
    for bad in _NON_CRAWLABLE_SCHEMES:
        if low.startswith(bad):
            raise UrlxError(f"non-crawlable scheme: {bad}")
    try:
        abs_url = _resolve(base, ref)
    except UrlxError as exc:
        raise UrlxError(f"parse ref {reference!r}: {exc}") from exc
    if abs_url.scheme not in ("http", "https"):
        raise UrlxError(f"non-http scheme: {abs_url.scheme!r}")
    if abs_url.host is None:
        raise UrlxError("reference has no host")
    return _canonical(abs_url, root=False, sort_query=sort_query, strip_www=strip_www)


_NON_CRAWLABLE_SCHEMES: Final[tuple[str, ...]] = (
    "javascript:",
    "mailto:",
    "tel:",
    "data:",
    "blob:",
    "about:",
    "ftp:",
    "sms:",
)


def canonicalize(u: Url, sort_query: bool, strip_www: bool) -> Url:
    """Canonicalize an already parsed absolute URL at a boundary that did not
    produce it through :func:`normalize`, such as a sitemap parser or browser
    result."""
    return _canonical(u, root=False, sort_query=sort_query, strip_www=strip_www)


def original_image(u: Url) -> Url | None:
    """Return the untransformed URL for an image CDN width variant.

    Many image CDNs expose resized derivatives with a ``width=`` query
    parameter. Removing that parameter requests the source image while
    retaining cache-busting and other transformation parameters. Shopify's
    ``amp;width=`` form uses ``;`` as a query separator, so accept both
    separators. Returns ``None`` when there is no ``width`` parameter; only
    ``key=value`` pairs count, so a bare ``?width`` is left alone.
    """
    query = u.query
    if query is None:
        return None
    pairs = _split_query_pairs(query)
    if not any(_query_key(part) == "width" for part in pairs):
        return None
    kept = [part for part in pairs if _query_key(part) != "width"]
    joined = "&".join(kept)
    return replace(u, query=joined or None)


def _split_query_pairs(query: str) -> list[str]:
    """Split a query on both separators the CDNs in the wild use: ``&`` and ``;``."""
    return query.replace(";", "&").split("&")


def _query_key(part: str) -> str | None:
    """The key of a query pair, or ``None`` when the pair has no ``=``.

    A bare word such as the ``width`` in ``?width`` is not a key/value pair at
    all (``split_once('=')`` in ``src/urlx.rs:131``), so it neither counts as a
    ``width`` parameter nor is removed with one.
    """
    key, sep, _ = part.partition("=")
    return key if sep else None


def _canonical(u: Url, root: bool, sort_query: bool, strip_www: bool) -> Url:
    """Lower-case scheme/host, drop the fragment and any default port, and clean
    the path while preserving a meaningful trailing slash. When ``root`` is true
    an empty path becomes "/".

    When ``strip_www`` is true, a ``www.`` prefix is stripped only from a
    three-label host such as ``www.example.com``. Hosts with another subdomain,
    such as ``www.foo.example.com``, are left alone.

    When ``sort_query`` is true, ``&``-delimited query parameters are sorted by
    key so that ``?b=2&a=1`` and ``?a=1&b=2`` produce the same canonical URL.

    For Substack CDN (``substackcdn.com/image/fetch/…``) URLs, the Imgix
    transform parameters are stripped so that all size/format variants of the
    same source image collapse to a single canonical form.
    """
    scheme = u.scheme.lower()
    host = u.host.lower() if u.host is not None else None
    port = u.port
    # Strip default ports.
    if (scheme == "http" and port == 80) or (scheme == "https" and port == 443):
        port = None
    # Strip www. only when it is the sole subdomain. A host such as
    # www.foo.example.com is a distinct subdomain and must be fetched as-is.
    if strip_www and host is not None:
        labels = host.split(".")
        if len(labels) == 3 and labels[0] == "www":
            host = ".".join(labels[1:])
    path = u.path
    if path == "":
        new_path = "/" if root else ""
    else:
        trailing = path.endswith("/")
        cleaned = _clean_path(path)
        if cleaned == ".":
            cleaned = "/"
        if trailing and cleaned != "/":
            new_path = f"{cleaned}/"
        else:
            new_path = cleaned
    raw = u.query or ""
    sorted_raw = _sort_query_pairs(raw) if (sort_query and raw != "") else raw
    safe = _safe_raw_query(sorted_raw)
    canonical_url = replace(
        u,
        scheme=scheme,
        host=host,
        port=port,
        path=new_path,
        query=safe if safe != "" else None,
        fragment=None,
    )
    # Strip Substack CDN transform parameters so all variants of the same source
    # image collapse to one canonical URL for dedup purposes.
    return _canonical_substack_cdn(canonical_url)


def _canonical_substack_cdn(u: Url) -> Url:
    """Strip Imgix/Substack CDN transform parameters from a URL, keeping only the
    source image URL. Different size/format variants of the same image (e.g.
    w_1456 vs w_320) collapse to the same canonical form, so the seen-set
    naturally deduplicates them.

    Only applies to ``substackcdn.com/image/fetch/…`` URLs.
    """
    if u.host != "substackcdn.com":
        return u
    path = u.path
    if not path.startswith("/image/fetch/"):
        return u
    # The path has the form:
    #   /image/fetch/param1,param2,...,paramN/https%3A%2F%2Fsource...
    # Find the start of the source URL (the last occurrence of "http" in the
    # path, which marks the encoded source URL).
    pos = path.rfind("http")
    if pos >= 0:
        return replace(u, path=f"/image/fetch/{path[pos:]}")
    return u


def _clean_path(p: str) -> str:
    """Collapse multiple slashes and resolve ``.`` and ``..`` segments."""
    out: list[str] = []
    for seg in p.split("/"):
        if seg in ("", "."):
            continue
        if seg == "..":
            if out:
                out.pop()
            continue
        out.append(seg)
    if not out:
        return "/" if p.startswith("/") else "."
    joined = "/".join(out)
    return f"/{joined}" if p.startswith("/") else joined


def _safe_raw_query(raw: str) -> str:
    """Percent-encode the characters a query string is not allowed to carry on
    the wire (a space, a control byte, a non-ASCII byte) while leaving
    everything already legal untouched, including existing %XX escapes and the
    query sub-delimiters a cache-buster relies on."""
    if raw == "":
        return ""
    bytes_ = raw.encode("utf-8")
    out: list[str] = []
    i = 0
    while i < len(bytes_):
        ch = bytes_[i]
        if ch == 0x25 and i + 2 < len(bytes_) and _is_hex(bytes_[i + 1]) and _is_hex(bytes_[i + 2]):
            out.append(bytes_[i : i + 3].decode("ascii"))
            i += 3
        elif _query_byte_allowed(ch):
            out.append(chr(ch))
            i += 1
        else:
            out.append(f"%{_HEX_DIGITS[ch >> 4]}{_HEX_DIGITS[ch & 0x0F]}")
            i += 1
    return "".join(out)


def _query_byte_allowed(ch: int) -> bool:
    return (
        ord("a") <= ch <= ord("z")
        or ord("A") <= ch <= ord("Z")
        or ord("0") <= ch <= ord("9")
        or ch in _QUERY_ALLOWED_BYTES
    )


_QUERY_ALLOWED_BYTES: Final[frozenset[int]] = frozenset(b"-._~!$&'()*+,;=:@/?")


def _is_hex(ch: int) -> bool:
    return ch in b"0123456789abcdefABCDEF"


def _sort_query_pairs(raw: str) -> str:
    """Sort ``&``-delimited key=value pairs by key so that URLs differing only in
    parameter order produce the same canonical form. Duplicate keys preserve
    their relative order (stable sort). Pairs without ``=`` are treated as
    having an empty value with the full string as the key."""
    if raw == "":
        return ""
    pairs = raw.split("&")
    if len(pairs) <= 1:
        return raw
    indexed = list(enumerate(pairs))
    indexed.sort(key=lambda item: (_sort_key(item[1]), item[0]))
    return "&".join(pair for _, pair in indexed)


def _sort_key(part: str) -> str:
    """The sort key of a query pair: the text before its first ``=``, or the
    whole pair when it has none (``src/urlx.rs:322``)."""
    return part.split("=", 1)[0]


# --------------------------------------------------------------------------
# Crawl direction
# --------------------------------------------------------------------------


class TraversalDirection(enum.Enum):
    """How a candidate URL's path relates to a referrer page's path."""

    # Candidate is in the same directory as the referrer (sibling).
    SAME = "same"
    # Candidate is in a subdirectory of the referrer.
    DOWN = "down"
    # Candidate requires going up one or more directory levels.
    UP = "up"


def traversal_direction(referrer: Url, candidate: Url) -> TraversalDirection:
    """Determine whether ``candidate`` goes up, down, or stays at the same
    directory level relative to ``referrer``. The direction is computed solely
    from URL paths; scheme/host differences must be checked separately."""
    ref_segs = [s for s in referrer.path.rstrip("/").split("/") if s]
    cand_segs = [s for s in candidate.path.rstrip("/").split("/") if s]
    common = 0
    limit = min(len(ref_segs), len(cand_segs))
    while common < limit and ref_segs[common] == cand_segs[common]:
        common += 1
    ref_remaining = len(ref_segs) - common
    cand_remaining = len(cand_segs) - common
    if ref_remaining == 0 and cand_remaining > 0:
        return TraversalDirection.DOWN
    if ref_remaining == 0 and cand_remaining == 0:
        return TraversalDirection.SAME
    return TraversalDirection.UP


def key(u: Url) -> str:
    """The canonical string form used to dedup pages and assets.

    Trailing slashes are stripped from non-root paths so that ``/page`` and
    ``/page/`` collapse to the same key — the two almost always serve identical
    content, and failing to dedup them causes every sitemap URL to be
    re-rendered on resume."""
    path = u.path
    if len(path) > 1 and path.endswith("/"):
        return str(replace(u, path=path[:-1]))
    return str(u)


# --------------------------------------------------------------------------
# Scope
# --------------------------------------------------------------------------


@dataclass(frozen=True, slots=True)
class SubdomainsNone:
    """Exact host match only — no subdomains are in scope."""


@dataclass(frozen=True, slots=True)
class SubdomainsAll:
    """All subdomains of the seed host are in scope (go down, never up)."""


@dataclass(frozen=True, slots=True)
class SubdomainsSome:
    """Only the listed subdomain prefixes (and their own subdomains) are in scope."""

    prefixes: tuple[str, ...]


type Subdomains = SubdomainsNone | SubdomainsAll | SubdomainsSome


@dataclass(frozen=True, slots=True)
class ScopeConfig:
    """Controls which page URLs are in scope for crawling."""

    subdomains: Subdomains
    scope_prefix: str = ""
    exclude_paths: tuple[str, ...] = ()


def same_site(seed: Url, u: Url, sub: Subdomains) -> bool:
    """Whether ``u`` belongs to the seed's site: the same host, or a subdomain of
    it as governed by ``sub``."""
    seed_host = seed.host or ""
    host = u.host or ""
    if seed_host == host:
        return True
    if isinstance(sub, SubdomainsNone):
        return False
    if isinstance(sub, SubdomainsAll):
        return host.endswith(f".{seed_host}")
    return any(host == f"{prefix}.{seed_host}" or host.endswith(f".{prefix}.{seed_host}") for prefix in sub.prefixes)


def same_registrable_domain(seed: Url, u: Url) -> bool:
    """Whether ``u`` shares the seed's registrable domain (its eTLD+1). Falls
    back to exact host match since we avoid the PSL dependency. Sites using
    subdomain CDNs will need ``--all-asset-hosts``."""
    return (seed.host or "") == (u.host or "")


def ext(u: Url) -> str:
    """The file extension of a URL's last path segment, including the leading dot
    (".pdf", ".PDF"), or "" when there is none. The case of the original URL path
    is preserved; callers must do their own lowercasing when comparing against a
    normalised set."""
    seg = _last_segment(u.path)
    dot = seg.rfind(".")
    return seg[dot:] if dot >= 0 else ""


def in_scope(seed: Url, u: Url, cfg: ScopeConfig) -> bool:
    """Whether ``u`` should be crawled as a page given the seed and ``cfg``."""
    if not same_site(seed, u, cfg.subdomains):
        return False
    if cfg.scope_prefix != "" and not u.path.startswith(cfg.scope_prefix):
        return False
    return all(not ex or ex not in u.path for ex in cfg.exclude_paths)


def likely_page(u: Url) -> bool:
    """Whether an ``<a href>`` target should be rendered as a page rather than
    downloaded as a file."""
    return ext(u).lower() not in _BINARY_EXTS


# URL path patterns that should never be crawled — shopping carts, auth flows,
# search pages, admin panels, and other non-archivable content. Patterns use `*`
# as a wildcard matching any sequence of characters. An unanchored pattern
# matches any path that starts with it (robots.txt prefix semantics, not segment
# boundaries).
PAGE_DISALLOW: Final[tuple[str, ...]] = (
    # ## begin shopify
    "/admin",
    "/*/admin",
    "/cart",
    "/*/cart",
    "/checkout",
    "/*/checkout",
    "/checkouts",
    "/*/checkouts",
    "/orders",
    "/*/orders",
    "/account",
    "/*/account",
    "/accounts",
    "/*/accounts",
    "/services",
    "/*/services",
    "/sf_*",
    "/recommendations/products",
    "/*/recommendations/products",
    # web-pixels sandbox scripts (tracking/analytics)
    "/web-pixels@",
    "/*/web-pixels@",
    # customer authentication (Shopify login flow)
    "/customer_authentication",
    "/*/customer_authentication",
    # crawl traps: sort, filter, and pagination variations
    "/collections/*sort_by*",
    "/*/collections/*sort_by*",
    "/collections/*+*",
    "/*/collections/*+*",
    "/blogs/*+*",
    "/*/blogs/*+*",
    # ## end shopify
    # ## begin generic
    "/basket",
    "/*/basket",
    "/login",
    "/*/login",
    "/signin",
    "/*/signin",
    "/signup",
    "/*/signup",
    "/register",
    "/*/register",
    "/wishlist",
    "/*/wishlist",
    "/search",
    "/*/search",
    "/cdn-cgi",
    "/*/cdn-cgi",
    # ## end generic
)

# Plain prefix patterns (no wildcard) — checked via startswith in a tight loop.
# Extracted from PAGE_DISALLOW at import so we never re-split or branch on `*`
# at match time.
_DISALLOW_PLAIN: Final[tuple[str, ...]] = tuple(p for p in PAGE_DISALLOW if "*" not in p)

# Wildcard patterns — pre-split on `*` once so every match is just segment
# scanning with no allocation.
_DISALLOW_GLOB: Final[tuple[tuple[str, ...], ...]] = tuple(
    tuple(p.split("*")) for p in PAGE_DISALLOW if "*" in p
)


def substack_archive_page(u: Url) -> bool:
    """Substack ``/archive`` pages are paginated post directories, not real
    content. Crawling them wastes time — they're just noisy index pages with no
    unique content."""
    host = u.host or ""
    if not host.endswith("substack.com"):
        return False
    path = u.path
    return path == "/archive" or path.startswith("/archive/")


def disallowed_page(u: Url) -> bool:
    """Whether ``u`` matches a built-in page disallow pattern. These pages are
    never enqueued — not even for the seed URL."""
    path = u.path.lower()

    # Fast path: plain prefix matches. A single startswith per pattern, no
    # branching, no allocation.
    if any(path.startswith(p) for p in _DISALLOW_PLAIN):
        return True

    # Slower path: patterns with * wildcards. Segments are pre-split; every call
    # avoids the split() allocation that a pattern matcher would need.
    return any(_match_glob(segs, path) for segs in _DISALLOW_GLOB)


def _match_glob(segs: tuple[str, ...], path: str) -> bool:
    pos = 0
    for i, seg in enumerate(segs):
        if seg == "":
            continue
        if i == 0:
            if not path.startswith(seg):
                return False
            pos += len(seg)
        else:
            idx = path.find(seg, pos)
            if idx < 0:
                return False
            pos = idx + len(seg)
    return True


def is_tracking_subdomain(host: str) -> bool:
    """Whether a hostname has ``pixel`` as one of its dot-separated components.
    Catches ``pixel.wp.com``, ``pixel.facebook.com``, ``pixel.<anything>.com``.
    A subdomain literally named ``pixel`` is overwhelmingly a tracking endpoint."""
    return any(part == "pixel" for part in host.lower().split("."))


# Well-known asset paths the browser auto-fetches on every page load. These have
# no archival value and waste a request.
_BROWSER_AUTO_FETCH_PATHS: Final[frozenset[str]] = frozenset({"favicon.ico"})

# Path substrings that disqualify an asset — these match across all hosts and are
# checked via ``in`` against the URL path.
_ASSET_PATH_BLACKLIST: Final[tuple[str, ...]] = ("/web-pixels@",)

# Hosts that serve Imgix-style CDN transform URLs. We allow these through (they
# serve real images) but filter the same patterns on other hosts.
_CDN_ORIGIN_HOSTS: Final[tuple[str, ...]] = ("substackcdn.com",)


def is_shopify_checkout_web(u: Url) -> bool:
    """Shopify's checkout-web bundles are preloaded on storefront pages for
    accelerated checkout. They cannot make a JavaScript-free offline mirror
    functional, so they are excluded from asset capture and browser requests."""
    path = u.path.rstrip("/")
    return path == "/cdn/shopifycloud/checkout-web" or path.startswith("/cdn/shopifycloud/checkout-web/")


def blacklisted_asset(u: Url) -> bool:
    """Whether ``u`` is a well-known browser auto-fetch path or a CDN fragment URL
    that should never be enqueued for download."""
    if is_shopify_checkout_web(u):
        return True
    path = u.path.rstrip("/")
    if _last_segment(path) in _BROWSER_AUTO_FETCH_PATHS:
        return True
    if any(pat in path for pat in _ASSET_PATH_BLACKLIST):
        return True
    return _is_cdn_fragment_url(u)


def _is_cdn_fragment_url(u: Url) -> bool:
    """Whether a URL is a CDN transform fragment — a path segment that is a
    standalone Imgix/Substack CDN parameter rather than a real resource.

    On non-CDN hosts (like the publication domain), these are always 404s caused
    by misparsed srcset values. On CDN hosts, the bare ``$s_`` signature
    fragments (without a source URL) are also garbage.
    """
    host = u.host or ""
    is_cdn_host = any(host == h or host.endswith(f".{h}") for h in _CDN_ORIGIN_HOSTS)
    path = u.path
    has_source_url = "http" in path  # encoded source URL in path
    for seg in path.split("/"):
        if not seg or not _is_cdn_param_segment(seg):
            continue
        # On a non-CDN host, any CDN param segment means the URL is garbage.
        if not is_cdn_host:
            return True
        # On a CDN host, reject only if the URL is a bare fragment (no source
        # image URL embedded in the path).
        if not has_source_url:
            return True
    return False


def _is_cdn_param_segment(seg: str) -> bool:
    """Whether a path segment looks like an Imgix/Substack CDN transform
    parameter — never a real resource on its own.

    Also checks comma-separated sub-parts within the segment, since CDN URLs can
    embed multiple comma-separated transforms in one path segment.
    """
    # Check the segment as a whole first.
    if _is_single_cdn_param(seg):
        return True
    # Check each comma-separated sub-part — a segment like
    # "w_424,c_limit,f_webp" is composed entirely of CDN params.
    if "," in seg:
        parts = seg.split(",")
        if len(parts) >= 2 and all(_is_single_cdn_param(p) for p in parts):
            return True
    return False


def _is_single_cdn_param(seg: str) -> bool:
    # $s_!...! — Imgix signature fragment.
    if seg.startswith("$s_!") and seg.endswith("!"):
        return True
    # w_\d+, h_\d+ — width/height constraints. Like the Rust ``all()`` over the
    # remainder's bytes, an empty remainder counts as a match.
    if seg.startswith("w_") and _all_digits(seg[2:]):
        return True
    if seg.startswith("h_") and _all_digits(seg[2:]):
        return True
    # c_\w+ / f_\w+ — crop/fit mode, format.
    if any(_is_prefixed_word(seg, prefix, allow_colon=False) for prefix in ("c_", "f_")):
        return True
    # q_\w+ / fl_\w+ — quality, flags (both allow ':').
    return any(_is_prefixed_word(seg, prefix, allow_colon=True) for prefix in ("q_", "fl_"))


def _all_digits(rest: str) -> bool:
    return all(ord("0") <= ord(c) <= ord("9") for c in rest)


def _is_prefixed_word(seg: str, prefix: str, *, allow_colon: bool) -> bool:
    """Whether ``seg`` is ``prefix`` followed by one or more ASCII word bytes."""
    rest = seg.removeprefix(prefix)
    if rest == seg or rest == "":
        return False
    return all(
        ord("a") <= b <= ord("z")
        or ord("A") <= b <= ord("Z")
        or ord("0") <= b <= ord("9")
        or b == ord("_")
        or (allow_colon and b == ord(":"))
        for b in rest.encode("utf-8")
    )


# --------------------------------------------------------------------------
# URL → disk
# --------------------------------------------------------------------------

# Maximum number of bytes allowed in a single path component (filename) on
# virtually every modern filesystem (NAME_MAX on Linux/macOS).
_NAME_MAX: Final[int] = 255


def local_path(seed_host: str, u: Url, kind: Kind, reserved: str) -> str:
    """Map a canonical URL to a slash-separated path relative to the mirror root
    (``out/<seedHost>/``)."""
    reserved = reserved if reserved != "" else DEFAULT_RESERVED
    host = u.host or ""
    if kind is Kind.ASSET:
        directory, base = _split_asset(u)
        base = _apply_query(base, u)
        base = _truncate_name(base)
        return _join_clean((reserved, host, directory, base))
    directory = _collapse_index(u.path.strip("/"))
    leaf = _apply_query("index.html", u)
    if host.lower() == seed_host.lower():
        return _join_clean((directory, leaf))
    return _join_clean((host, directory, leaf))


def _collapse_index(p: str) -> str:
    for idx in ("index.html", "index.htm"):
        if p == idx:
            return ""
        suffix = f"/{idx}"
        if p.endswith(suffix):
            return p[: -len(suffix)]
    return p


def _split_asset(u: Url) -> tuple[str, str]:
    clean = u.path.strip("/")
    if clean == "":
        return ("", "index")
    if u.path.endswith("/"):
        return (clean, "index")
    i = clean.rfind("/")
    if i >= 0:
        return (clean[:i], clean[i + 1 :])
    return ("", clean)


def mime_to_ext(content_type: str) -> str | None:
    """The file extension implied by a Content-Type header, including the leading
    dot. Returns ``None`` when the type is unknown."""
    ct = whitespace.trim(content_type.split(";", 1)[0])
    return _MIME_EXT.get(ct)


_MIME_EXT: Final[dict[str, str]] = {
    "image/png": ".png",
    "image/jpeg": ".jpg",
    "image/gif": ".gif",
    "image/webp": ".webp",
    "image/svg+xml": ".svg",
    "image/x-icon": ".ico",
    "image/vnd.microsoft.icon": ".ico",
    "image/bmp": ".bmp",
    "image/tiff": ".tiff",
    "text/css": ".css",
    "text/javascript": ".js",
    "application/javascript": ".js",
    "text/html": ".html",
    "text/plain": ".txt",
    "application/json": ".json",
    "application/xml": ".xml",
    "text/xml": ".xml",
    "application/pdf": ".pdf",
    "application/zip": ".zip",
    "application/gzip": ".gz",
    "application/x-gzip": ".gz",
    "font/woff": ".woff",
    "font/woff2": ".woff2",
    "font/ttf": ".ttf",
    "application/x-font-ttf": ".ttf",
    "font/sfnt": ".ttf",
    "font/otf": ".otf",
    "application/x-font-opentype": ".otf",
    "video/mp4": ".mp4",
    "video/webm": ".webm",
    "audio/mpeg": ".mp3",
    "audio/ogg": ".oga",
}


def _apply_query(name: str, u: Url) -> str:
    """Fold a URL's query string into a filename as ``__q-<hash>``, inserting it
    before the extension so the file keeps a sensible suffix."""
    raw = u.query or ""
    if raw == "":
        return name
    suffix = f"__q-{_sha256_hex(raw)[:6]}"
    dot = name.rfind(".")
    if dot > 0:
        return f"{name[:dot]}{suffix}{name[dot:]}"
    return f"{name}{suffix}"


def _truncate_name(name: str) -> str:
    """Clamp a leaf filename to at most ``_NAME_MAX`` bytes while preserving its
    extension and appending a short hash of the original name (``__t-<hash>``) so
    that two distinct long names that would otherwise truncate to the same stem
    still map to different files. Because this runs inside :func:`local_path` —
    the single contract shared by the asset writer and the HTML/CSS rewriter —
    both sides agree on the truncated path automatically."""
    if _byte_len(name) <= _NAME_MAX:
        return name
    tag = f"__t-{_sha256_hex(name)[:8]}"
    dot = name.rfind(".")
    if dot > 0:
        stem, ext = name[:dot], name[dot:]
    else:
        stem, ext = name, ""
    # If the extension alone is absurdly long, drop it and keep only the tag so
    # the result still fits.
    if _byte_len(tag) + _byte_len(ext) >= _NAME_MAX:
        keep = _NAME_MAX - _byte_len(tag)
        return f"{_take_char_prefix(stem, keep)}{tag}"
    budget = _NAME_MAX - _byte_len(tag) - _byte_len(ext)
    return f"{_take_char_prefix(stem, budget)}{tag}{ext}"


def _byte_len(s: str) -> int:
    return len(s.encode("utf-8"))


def _take_char_prefix(s: str, max_bytes: int) -> str:
    """The longest prefix of ``s`` that is at most ``max_bytes`` bytes and ends on
    a UTF-8 char boundary."""
    total = 0
    for i, ch in enumerate(s):
        n = _byte_len(ch)
        if total + n > max_bytes:
            return s[:i]
        total += n
    return s


def _sha256_hex(data: str) -> str:
    return hashlib.sha256(data.encode("utf-8")).hexdigest()


def rel(from_dir: str, to_file: str) -> str:
    """The relative link from the directory of ``from_dir`` to ``to_file``, both
    slash paths relative to the mirror root. The result always uses '/'.

    Each path segment is percent-encoded per RFC 3986 so that any byte outside
    the pchar set (e.g. %, space, non-ASCII) survives HTTP percent-decoding when
    the browser fetches the rewritten URL from a plain file server."""
    from_path = _clean_path(f"/{from_dir.lstrip('/')}")
    to_path = _clean_path(f"/{to_file.lstrip('/')}")
    r = _rel_path(from_path, to_path)
    if r == "":
        return "."
    return "/".join(_encode_path_segment(seg) for seg in r.split("/"))


# Bytes that may appear unescaped in a URL path segment (RFC 3986 pchar).
_PCHAR_BYTES: Final[frozenset[int]] = frozenset(
    b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-._~!$&'()*+,;=:@"
)
_PATH_SEGMENT_ENCODE_SET: Final[frozenset[int]] = frozenset(range(0x100)) - _PCHAR_BYTES


def _encode_path_segment(seg: str) -> str:
    """Percent-encode bytes in a URL path segment that are not valid pchar.
    Fast-path: returns the segment unchanged when every byte is already valid."""
    raw = seg.encode("utf-8")
    if all(b in _PCHAR_BYTES for b in raw):
        return seg
    return _percent_encode(seg, _PATH_SEGMENT_ENCODE_SET)


def _rel_path(from_dir: str, to_file: str) -> str:
    from_segs = [s for s in from_dir.split("/") if s]
    to_segs = [s for s in to_file.split("/") if s]
    i = 0
    limit = min(len(from_segs), len(to_segs))
    while i < limit and from_segs[i] == to_segs[i]:
        i += 1
    out = [".."] * (len(from_segs) - i)
    out.extend(to_segs[i:])
    return "/".join(out)


def dir(file: str) -> str:  # noqa: A001 — the Rust name; see src/urlx.rs dir()
    """The directory portion of a slash file path."""
    i = file.rfind("/")
    return "" if i < 0 else file[:i]


def _join_clean(elems: tuple[str, ...]) -> str:
    """Join path elements with '/', dropping empties."""
    return "/".join(e for e in (el.strip("/") for el in elems) if e != "")


def _last_segment(p: str) -> str:
    p = p.rstrip("/")
    i = p.rfind("/")
    return p[i + 1 :] if i >= 0 else p
