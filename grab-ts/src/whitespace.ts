export function is_whitespace(character: string): boolean {
  return /^\p{White_Space}$/u.test(character);
}

export function trim_whitespace(value: string): string {
  return value.replace(/^\p{White_Space}+/u, "").replace(/\p{White_Space}+$/u, "");
}

export function split_whitespace(value: string): string[] {
  const trimmed = trim_whitespace(value);
  return trimmed === "" ? [] : trimmed.split(/\p{White_Space}+/u);
}
