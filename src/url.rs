use std::fmt;
use std::net::{Ipv4Addr, Ipv6Addr};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Host {
    Domain(String),
    Ipv4(Ipv4Addr),
    Ipv6(Ipv6Addr),
}

impl fmt::Display for Host {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Domain(domain) => f.write_str(domain),
            Self::Ipv4(address) => write!(f, "{address}"),
            Self::Ipv6(address) => write!(f, "[{address}]"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum UrlError {
    MissingScheme,
    MissingAuthority,
    EmptyHost,
    InvalidHost,
    InvalidPort,
}

impl fmt::Display for UrlError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::MissingScheme => "relative URL without a base",
            Self::MissingAuthority => "URL has no authority",
            Self::EmptyHost => "empty host",
            Self::InvalidHost => "invalid host",
            Self::InvalidPort => "invalid port",
        })
    }
}

impl std::error::Error for UrlError {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Url {
    scheme: String,
    username: String,
    password: Option<String>,
    host: Option<Host>,
    port: Option<u16>,
    path: String,
    query: Option<String>,
    fragment: Option<String>,
}

fn default_port(scheme: &str) -> Option<u16> {
    match scheme {
        "http" | "ws" => Some(80),
        "https" | "wss" => Some(443),
        "ftp" => Some(21),
        _ => None,
    }
}

fn is_special(scheme: &str) -> bool {
    matches!(scheme, "http" | "https" | "ws" | "wss" | "ftp")
}

fn parse_host(raw: &str, special: bool) -> Result<Host, UrlError> {
    if let Some(inner) = raw.strip_prefix('[') {
        let inner = inner.strip_suffix(']').ok_or(UrlError::InvalidHost)?;
        return inner
            .parse()
            .map(Host::Ipv6)
            .map_err(|_| UrlError::InvalidHost);
    }
    if raw.is_empty() {
        return Err(UrlError::EmptyHost);
    }
    let forbidden = |c: char| {
        !c.is_ascii()
            || c.is_ascii_control()
            || matches!(
                c,
                ' ' | '#' | '%' | '/' | ':' | '<' | '>' | '?' | '@' | '[' | '\\' | ']' | '^' | '|'
            )
    };
    if raw.chars().any(forbidden) {
        return Err(UrlError::InvalidHost);
    }
    if !special {
        return Ok(Host::Domain(raw.to_owned()));
    }
    let lowered = raw.to_ascii_lowercase();
    Ok(lowered
        .parse()
        .map_or(Host::Domain(lowered), Host::Ipv4))
}

impl Url {
    pub(crate) fn parse(input: &str) -> Result<Self, UrlError> {
        let input = input.trim_matches(|c: char| c.is_ascii_control() || c == ' ');
        let (scheme, rest) = input.split_once(':').ok_or(UrlError::MissingScheme)?;
        let mut scheme_chars = scheme.chars();
        let valid_scheme = scheme_chars.next().is_some_and(|c| c.is_ascii_alphabetic())
            && scheme_chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'));
        if !valid_scheme {
            return Err(UrlError::MissingScheme);
        }
        let scheme = scheme.to_ascii_lowercase();
        let special = is_special(&scheme);
        let rest = rest.strip_prefix("//").ok_or(UrlError::MissingAuthority)?;

        let (rest, fragment) = match rest.split_once('#') {
            Some((rest, fragment)) => (rest, Some(fragment.to_owned())),
            None => (rest, None),
        };
        let (rest, query) = match rest.split_once('?') {
            Some((rest, query)) => (rest, Some(query.to_owned())),
            None => (rest, None),
        };
        let (authority, path) = rest
            .find('/')
            .map_or((rest, ""), |index| rest.split_at(index));

        let (userinfo, host_port) = match authority.rsplit_once('@') {
            Some((userinfo, host_port)) => (Some(userinfo), host_port),
            None => (None, authority),
        };
        let (username, password) = match userinfo {
            Some(userinfo) => match userinfo.split_once(':') {
                Some((username, password)) => (username.to_owned(), Some(password.to_owned())),
                None => (userinfo.to_owned(), None),
            },
            None => (String::new(), None),
        };

        let host_end = if host_port.starts_with('[') {
            host_port.find(']').map(|index| index + 1)
        } else {
            Some(host_port.find(':').unwrap_or(host_port.len()))
        }
        .ok_or(UrlError::InvalidHost)?;
        let (raw_host, raw_port) = host_port.split_at(host_end);
        let host = match parse_host(raw_host, special) {
            Ok(host) => Some(host),
            Err(UrlError::EmptyHost) if !special => None,
            Err(error) => return Err(error),
        };
        let port = match raw_port.strip_prefix(':') {
            None if raw_port.is_empty() => None,
            None => return Err(UrlError::InvalidHost),
            Some("") => None,
            Some(digits) => {
                if !digits.bytes().all(|b| b.is_ascii_digit()) {
                    return Err(UrlError::InvalidPort);
                }
                Some(digits.parse::<u16>().map_err(|_| UrlError::InvalidPort)?)
            }
        };
        let port = port.filter(|port| Some(*port) != default_port(&scheme));

        let path = if path.is_empty() && special {
            "/".to_owned()
        } else {
            path.to_owned()
        };
        Ok(Self {
            scheme,
            username,
            password,
            host,
            port,
            path,
            query,
            fragment,
        })
    }

    pub(crate) fn scheme(&self) -> &str {
        &self.scheme
    }

    pub(crate) fn username(&self) -> &str {
        &self.username
    }

    pub(crate) fn password(&self) -> Option<&str> {
        self.password.as_deref()
    }

    pub(crate) fn host(&self) -> Option<&Host> {
        self.host.as_ref()
    }

    pub(crate) fn host_str(&self) -> Option<String> {
        self.host.as_ref().map(ToString::to_string)
    }

    pub(crate) fn port_or_known_default(&self) -> Option<u16> {
        self.port.or_else(|| default_port(&self.scheme))
    }

    pub(crate) fn path(&self) -> &str {
        &self.path
    }

    pub(crate) fn query(&self) -> Option<&str> {
        self.query.as_deref()
    }

    pub(crate) fn fragment(&self) -> Option<&str> {
        self.fragment.as_deref()
    }

    pub(crate) fn http_origin(&self) -> Option<String> {
        if !matches!(self.scheme.as_str(), "http" | "https") {
            return None;
        }
        let host = self.host.as_ref()?;
        Some(match self.port {
            Some(port) => format!("{}://{host}:{port}", self.scheme),
            None => format!("{}://{host}", self.scheme),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_every_component() {
        let url = Url::parse("WS://user:pw@[::1]:9222/devtools/page/A?x=1&y=%2F#frag").unwrap();
        assert_eq!(url.scheme(), "ws");
        assert_eq!(url.username(), "user");
        assert_eq!(url.password(), Some("pw"));
        assert_eq!(url.host(), Some(&Host::Ipv6(Ipv6Addr::LOCALHOST)));
        assert_eq!(url.host_str().as_deref(), Some("[::1]"));
        assert_eq!(url.port_or_known_default(), Some(9222));
        assert_eq!(url.path(), "/devtools/page/A");
        assert_eq!(url.query(), Some("x=1&y=%2F"));
        assert_eq!(url.fragment(), Some("frag"));
    }

    #[test]
    fn special_schemes_default_the_path_and_port() {
        let url = Url::parse("http://Example.TEST").unwrap();
        assert_eq!(url.host(), Some(&Host::Domain("example.test".to_owned())));
        assert_eq!(url.path(), "/");
        assert_eq!(url.port_or_known_default(), Some(80));
        assert_eq!(Url::parse("chrome-extension://abc/x").unwrap().port_or_known_default(), None);
    }

    #[test]
    fn origin_omits_default_ports_and_rejects_other_schemes() {
        let origin = |input: &str| Url::parse(input).ok().and_then(|url| url.http_origin());
        assert_eq!(origin("https://a.test:443/x?y").as_deref(), Some("https://a.test"));
        assert_eq!(origin("http://A.test:8080/").as_deref(), Some("http://a.test:8080"));
        assert_eq!(origin("http://127.0.0.1:80/").as_deref(), Some("http://127.0.0.1"));
        assert_eq!(origin("ws://a.test/"), None);
        assert_eq!(origin("about:blank"), None);
    }

    #[test]
    fn chrome_extension_host_is_the_extension_id() {
        let url = Url::parse("chrome-extension://cjpalhdlnbpafiamejdnhcphjbkeiagm/popup.html").unwrap();
        assert_eq!(url.scheme(), "chrome-extension");
        assert_eq!(url.host_str().as_deref(), Some("cjpalhdlnbpafiamejdnhcphjbkeiagm"));
    }

    #[test]
    fn rejects_malformed_input() {
        for input in [
            "not a url",
            "/relative",
            "about:blank",
            "http://",
            "http://a b/",
            "http://a.test:99999/",
            "http://a.test:80x/",
            "http://[::1/",
            "http://exa%mple.test/",
        ] {
            assert!(Url::parse(input).is_err(), "{input}");
        }
    }
}
