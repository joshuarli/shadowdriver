import { readFile, writeFile } from "node:fs/promises";

interface Field extends TypeShape { name: string; optional?: boolean }
interface TypeShape { type?: string; $ref?: string; enum?: string[]; properties?: Field[]; items?: TypeShape }
interface TypeDefinition extends TypeShape { id: string }
interface Command { name: string; parameters?: Field[]; returns?: Field[] }
interface Event { name: string; parameters?: Field[] }
interface Domain { domain: string; types?: TypeDefinition[]; commands?: Command[]; events?: Event[] }
interface Protocol { domains: Domain[] }

const root = new URL("../", import.meta.url);
const domains: Domain[] = [];
for (const file of ["browser_protocol.json", "js_protocol.json"]) {
  const protocol = JSON.parse(await readFile(new URL(`../crates/shadowdriver-cdp-codegen/protocol/${file}`, root), "utf8")) as Protocol;
  domains.push(...protocol.domains);
}

function reference(value: string, domain: string, schema: boolean): string {
  const qualified = value.includes(".") ? value : `${domain}.${value}`;
  return `${qualified}${schema ? "Schema" : ""}`;
}

function object(fields: readonly Field[], domain: string, schema: boolean): string {
  const members = fields.map((field) => {
    const value = shape(field, domain, schema);
    return schema
      ? `${JSON.stringify(field.name)}: ${field.optional ? `S.optionalKey(${value})` : value}`
      : `${JSON.stringify(field.name)}${field.optional ? "?" : ""}: ${value}`;
  });
  return schema ? `S.Struct({ ${members.join(", ")} })` : `{ ${members.join("; ")} }`;
}

function shape(type: TypeShape, domain: string, schema: boolean): string {
  if (type.$ref !== undefined) return schema ? `S.suspend(() => ${reference(type.$ref, domain, true)})` : reference(type.$ref, domain, false);
  if (type.enum !== undefined) return schema ? `S.Literals(${JSON.stringify(type.enum)})` : type.enum.map((value) => JSON.stringify(value)).join(" | ");
  switch (type.type) {
    case "string": return schema ? "S.String" : "string";
    case "integer": return schema ? "S.Int" : "number";
    case "number": return schema ? "S.Finite" : "number";
    case "boolean": return schema ? "S.Boolean" : "boolean";
    case "array": {
      const item = shape(type.items ?? { type: "any" }, domain, schema);
      return schema ? `S.Array(${item})` : `Array<${item}>`;
    }
    case "object": return type.properties === undefined
      ? (schema ? "S.Record(S.String, S.MutableJson)" : "Record<string, JSONValue>")
      : object(type.properties, domain, schema);
    case "any": return schema ? "S.MutableJson" : "JSONValue";
    default: throw new Error(`unsupported protocol type ${JSON.stringify(type)}`);
  }
}

const output: string[] = [
  "// Generated CDP contracts and payload schemas. Changes belong in the protocol generator.",
  'import { Schema as S } from "effect";',
  'import { cdpCommand, cdpEvent, decodeProtocol } from "./protocol.ts";',
  'import type { CdpCommand } from "./protocol.ts";',
  'import type { JSONValue } from "./types.ts";',
];
for (const domain of domains) {
  output.push(`export namespace ${domain.domain} {`);
  for (const type of domain.types ?? []) {
    output.push(`  export type ${type.id} = ${shape(type, domain.domain, false)};`);
    output.push(`  export const ${type.id}Schema: S.ConstraintDecoder<unknown> = ${shape(type, domain.domain, true)};`);
    output.push(`  export function parse${type.id}(value: unknown): ${type.id} { return decodeProtocol<${type.id}>(${JSON.stringify(`${domain.domain}.${type.id}`)}, ${type.id}Schema, value); }`);
  }
  for (const command of domain.commands ?? []) {
    const name = command.name[0]!.toUpperCase() + command.name.slice(1);
    const parameters = command.parameters ?? [];
    output.push(`  export type ${name}Params = ${object(parameters, domain.domain, false)};`);
    output.push(`  export type ${name}Result = ${object(command.returns ?? [], domain.domain, false)};`);
    output.push(`  const ${name}ResultSchema: S.ConstraintDecoder<unknown> = ${object(command.returns ?? [], domain.domain, true)};`);
    output.push(`  export function ${command.name}(params: ${name}Params${parameters.every((field) => field.optional) ? " = {}" : ""}): CdpCommand<${name}Result> { return cdpCommand<${name}Result>(${JSON.stringify(`${domain.domain}.${command.name}`)}, params, ${name}ResultSchema); }`);
  }
  output.push("  export const events = {");
  for (const event of domain.events ?? []) {
    output.push(`    ${event.name}: cdpEvent<${object(event.parameters ?? [], domain.domain, false)}>(${JSON.stringify(`${domain.domain}.${event.name}`)}, ${object(event.parameters ?? [], domain.domain, true)}),`);
  }
  output.push("  };", "}");
}
const generated = output.join("\n") + "\n";
const target = new URL("src/protocol.generated.ts", root);
if (process.argv.includes("--check")) {
  if (await readFile(target, "utf8") !== generated) throw new Error("generated CDP contracts are stale; run pnpm run protocol:generate from ts/");
} else await writeFile(target, generated);
