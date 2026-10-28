export function is_system_error(error: unknown, code: string): boolean {
  return error instanceof Error && "code" in error && error.code === code;
}
