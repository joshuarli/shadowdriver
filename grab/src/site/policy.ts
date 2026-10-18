import { sha256HexSync } from "shadowdriver";
import type { Platform } from "./platform.ts";

export type ContributorTier = "generic" | "platform" | "site" | "cli";

export interface NamedRule {
  readonly id: string;
  readonly definition: string;
}

export interface RequestBlockRule {
  readonly id: string;
  readonly pattern: string;
}

export interface ReadinessIgnoreRule {
  readonly id: string;
  readonly signal: string;
}

export interface CaptureScalars {
  readonly auto_scroll?: boolean;
  readonly settle_timeout_ms?: number;
  readonly allow_seed_recapture?: boolean;
}

export interface PolicyPatch {
  readonly scalars?: CaptureScalars;
  readonly document_start_hooks?: readonly NamedRule[];
  readonly behavior_hooks?: readonly NamedRule[];
  readonly pre_capture_hooks?: readonly NamedRule[];
  readonly request_blocks?: readonly RequestBlockRule[];
  readonly readiness_ignores?: readonly ReadinessIgnoreRule[];
  readonly page_classifiers?: readonly NamedRule[];
  readonly rewrite_rules?: readonly NamedRule[];
}

export interface PolicyContribution {
  readonly id: string;
  readonly tier: ContributorTier;
  readonly reason: string;
  readonly patch: PolicyPatch;
}

export interface ResolvedCapturePolicy extends CaptureScalars {
  readonly document_start_hooks: readonly NamedRule[];
  readonly behavior_hooks: readonly NamedRule[];
  readonly pre_capture_hooks: readonly NamedRule[];
  readonly request_blocks: readonly RequestBlockRule[];
  readonly readiness_ignores: readonly ReadinessIgnoreRule[];
  readonly page_classifiers: readonly NamedRule[];
  readonly rewrite_rules: readonly NamedRule[];
  readonly contributors: readonly PolicyContribution[];
  stable_hash(): string;
}

export class PolicyError extends Error {}

export class DuplicateContributorError extends PolicyError {
  constructor(readonly tier: ContributorTier, readonly id: string) {
    super(`duplicate ${tier} policy contributor ${id}`);
  }
}

export class ScalarConflictError extends PolicyError {
  constructor(readonly tier: ContributorTier, readonly field: string, readonly first_contributor: string, readonly second_contributor: string) {
    super(`conflicting ${field} values at ${tier} tier: ${first_contributor} and ${second_contributor}`);
  }
}

export class DuplicateDefinitionError extends PolicyError {
  constructor(readonly category: string, readonly id: string, readonly first_contributor: string, readonly second_contributor: string) {
    super(`conflicting ${category} definition for ${id}: ${first_contributor} and ${second_contributor}`);
  }
}

const tiers: readonly ContributorTier[] = ["generic", "platform", "site", "cli"];
const categories = [
  ["document_start_hooks", "document-start hook"],
  ["behavior_hooks", "behavior hook"],
  ["pre_capture_hooks", "pre-capture hook"],
  ["request_blocks", "request block"],
  ["readiness_ignores", "readiness ignore"],
  ["page_classifiers", "page classifier"],
  ["rewrite_rules", "rewrite rule"],
] as const;

export function resolve_capture_policy(input: readonly PolicyContribution[]): ResolvedCapturePolicy {
  const contributors = [...input].sort((a, b) => tiers.indexOf(a.tier) - tiers.indexOf(b.tier) || compareUtf8(a.id, b.id));
  const seenContributors = new Set<string>();
  for (const item of contributors) {
    const key = `${item.tier}\0${item.id}`;
    if (seenContributors.has(key)) throw new DuplicateContributorError(item.tier, item.id);
    seenContributors.add(key);
  }
  const result: MutablePolicy = {
    document_start_hooks: [], behavior_hooks: [], pre_capture_hooks: [], request_blocks: [],
    readiness_ignores: [], page_classifiers: [], rewrite_rules: [], contributors,
  };
  const scalarOrigins = new Map<string, { tier: ContributorTier; value: boolean | number; id: string }>();
  const definitionOrigins = new Map<string, { definition: string; contributor: string }>();
  for (const item of contributors) {
    for (const field of ["auto_scroll", "settle_timeout_ms", "allow_seed_recapture"] as const) {
      const value = item.patch.scalars?.[field];
      if (value === undefined) continue;
      const origin = scalarOrigins.get(field);
      if (origin?.tier === item.tier && origin.value !== value) {
        throw new ScalarConflictError(item.tier, field, origin.id, item.id);
      }
      scalarOrigins.set(field, { tier: item.tier, value, id: item.id });
      Object.assign(result, { [field]: value });
    }
    for (const [property, category] of categories) {
      const target = result[property] as PolicyRule[];
      for (const rule of item.patch[property] ?? []) {
        const key = `${property}\0${rule.id}`;
        const origin = definitionOrigins.get(key);
        const definition = ruleDefinition(rule);
        if (origin !== undefined) {
          if (origin.definition !== definition) throw new DuplicateDefinitionError(category, rule.id, origin.contributor, item.id);
          continue;
        }
        definitionOrigins.set(key, { definition, contributor: item.id });
        target.push(rule as PolicyRule);
      }
    }
  }
  const immutable: ResolvedCapturePolicy = {
    ...result,
    stable_hash: () => sha256HexSync(resolvedContract(result)),
  };
  return immutable;
}

export function platform_contribution(platform: Platform): PolicyContribution {
  if (platform === "shopify") return {
    id: "platform.shopify", tier: "platform", reason: "rendered Shopify shell markers",
    patch: { request_blocks: [{ id: "shopify.checkout-web", pattern: "/cdn/shopifycloud/checkout-web/" }] },
  };
  return { id: "platform.substack", tier: "platform", reason: "rendered Substack shell markers", patch: {} };
}

export function exact_site_overrides(): readonly { readonly host: string; readonly contribution: PolicyContribution }[] {
  return [];
}

export function resolve_for_page(
  host: string,
  platform: Platform | null,
  options: { readonly scroll: boolean; readonly settle_ms: number },
): ResolvedCapturePolicy {
  const contributions: PolicyContribution[] = [{ id: "generic.grab-defaults", tier: "generic", reason: "generic offline capture", patch: {} }];
  if (platform !== null) contributions.push(platform_contribution(platform));
  const override = exact_site_overrides().find((item) => asciiLower(item.host) === asciiLower(host));
  if (override !== undefined) contributions.push(override.contribution);
  contributions.push({
    id: "cli.capture-options", tier: "cli", reason: "explicit effective CLI/configuration values",
    patch: { scalars: { auto_scroll: options.scroll, settle_timeout_ms: Math.min(Math.max(0, Math.trunc(options.settle_ms)), 0xffff_ffff_ffff_ffff), allow_seed_recapture: true } },
  });
  return resolve_capture_policy(contributions);
}

export function contributors_json(policy: ResolvedCapturePolicy): string {
  return `[${policy.contributors.map((item) => `{"id":"${escapeJson(item.id)}","tier":"${item.tier}","hash":"${contribution_hash(item)}"}`).join(",")}]`;
}

export function site_policy_hash(policy: ResolvedCapturePolicy): string { return policy.stable_hash(); }

export function contribution_hash(item: PolicyContribution): string {
  return sha256HexSync(atom(item.tier) + atom(item.id) + atom(item.reason) + atom(patchContract(item.patch)));
}

function resolvedContract(policy: MutablePolicy): string {
  let value = atom(debugBool(policy.auto_scroll)) + atom(debugNumber(policy.settle_timeout_ms)) + atom(debugBool(policy.allow_seed_recapture));
  for (const [property] of categories) for (const rule of policy[property]) value += atom(rule.id) + atom(ruleDefinition(rule));
  for (const item of policy.contributors) value += atom(item.tier) + atom(item.id) + atom(contribution_hash(item));
  return value;
}

function patchContract(patch: PolicyPatch): string {
  let value = atom(debugBool(patch.scalars?.auto_scroll)) + atom(debugNumber(patch.scalars?.settle_timeout_ms)) + atom(debugBool(patch.scalars?.allow_seed_recapture));
  for (const [property] of categories) for (const rule of patch[property] ?? []) value += atom(rule.id) + atom(ruleDefinition(rule));
  return value;
}

function atom(value: string): string { return `${new TextEncoder().encode(value).length}:${value}|`; }
function debugBool(value: boolean | undefined): string { return value === undefined ? "None" : value ? "Some(true)" : "Some(false)"; }
function debugNumber(value: number | undefined): string { return value === undefined ? "None" : `Some(${value})`; }
function ruleDefinition(rule: PolicyRule): string {
  if ("pattern" in rule) return rule.pattern;
  if ("signal" in rule) return rule.signal;
  return rule.definition;
}
function escapeJson(value: string): string { return value.replaceAll("\\", "\\\\").replaceAll('"', '\\"').replaceAll("\n", "\\n").replaceAll("\r", "\\r").replaceAll("\t", "\\t"); }
function asciiLower(value: string): string { return value.replace(/[A-Z]/g, (letter) => String.fromCharCode(letter.charCodeAt(0) + 32)); }
function compareUtf8(left: string, right: string): number {
  const a = new TextEncoder().encode(left), b = new TextEncoder().encode(right);
  for (let i = 0; i < Math.min(a.length, b.length); i++) if (a[i] !== b[i]) return a[i]! - b[i]!;
  return a.length - b.length;
}

type MutablePolicy = {
  auto_scroll?: boolean; settle_timeout_ms?: number; allow_seed_recapture?: boolean;
  document_start_hooks: NamedRule[]; behavior_hooks: NamedRule[]; pre_capture_hooks: NamedRule[];
  request_blocks: RequestBlockRule[]; readiness_ignores: ReadinessIgnoreRule[]; page_classifiers: NamedRule[];
  rewrite_rules: NamedRule[]; contributors: readonly PolicyContribution[];
};
type PolicyRule = NamedRule | RequestBlockRule | ReadinessIgnoreRule;
