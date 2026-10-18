import { split_whitespace } from "../src/check.ts";
import { highest_resolution_srcset_entry, is_hiding_style, merge_srcset_entries } from "../src/asset/html.ts";
import { is_whitespace, trim_whitespace } from "../src/whitespace.ts";
import { equal } from "./support.ts";

const SEPARATORS = ["\x1c", "\x1d", "\x1e", "\x1f"];

Deno.test("Rust whitespace splitting follows Unicode White_Space exactly", () => {
  const whitespace = [
    0x09, 0x0a, 0x0b, 0x0c, 0x0d, 0x20, 0x85, 0xa0, 0x1680,
    0x2000, 0x2001, 0x2002, 0x2003, 0x2004, 0x2005, 0x2006, 0x2007, 0x2008, 0x2009, 0x200a,
    0x2028, 0x2029, 0x202f, 0x205f, 0x3000,
  ];
  for (const codepoint of whitespace) {
    equal(is_whitespace(String.fromCodePoint(codepoint)), true);
    equal(split_whitespace("one" + String.fromCodePoint(codepoint) + "two"), ["one", "two"]);
  }
  for (const codepoint of [0x1c, 0x1d, 0x1e, 0x1f, 0x200b, 0xfeff, 0x00]) {
    const character = String.fromCodePoint(codepoint);
    equal(is_whitespace(character), false);
    equal(split_whitespace("one" + character + "two"), ["one" + character + "two"]);
    equal(split_whitespace(character), [character]);
  }
  equal(split_whitespace("  one \n two  "), ["one", "two"]);
  equal(split_whitespace(""), []);
  equal(trim_whitespace("\x1c padded \x1c"), "\x1c padded \x1c");
  equal(trim_whitespace(" \t padded \n "), "padded");
  equal(trim_whitespace("\x1c"), "\x1c");
  equal(trim_whitespace(""), "");
});

Deno.test("srcset candidates keep Rust non-whitespace control separators inside one field", () => {
  for (const separator of SEPARATORS) {
    const entry = "photo.png" + separator + "2x";
    equal(merge_srcset_entries(entry), [entry]);
    equal(highest_resolution_srcset_entry([entry, "other.png 1x"]), "other.png 1x");
  }
});

Deno.test("srcset descriptor parsing uses Unicode White_Space rather than JavaScript whitespace", () => {
  const nelEntry = "photo.png\u00852x";
  equal(highest_resolution_srcset_entry([nelEntry, "other.png 1x"]), nelEntry);
  const bomEntry = "photo.png\ufeff2x";
  equal(highest_resolution_srcset_entry([bomEntry, "other.png 1x"]), "other.png 1x");
});

Deno.test("hidden-style compaction preserves the Rust whitespace boundary", () => {
  equal(is_hiding_style("display:none"), true);
  for (const separator of SEPARATORS) equal(is_hiding_style("display:" + separator + "none"), false);
  equal(is_hiding_style("display:\u0085none"), true);
  equal(is_hiding_style("display:\ufeffnone"), false);
});
