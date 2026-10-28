# Static site policy

Grab policy modules describe decisions; the crawler and shadowdriver perform network, database, filesystem, and browser work. There is no dynamic plugin loading.

## Choose the owner

| Problem | Owner |
|---|---|
| Browser or web-platform capture behavior | shadowdriver |
| Generic JavaScript-free mirror behavior | grab core |
| Repeated CMS or platform behavior | grab platform policy |
| Behavior unique to one host | exact-site override |

Use capture evidence and replay verification to rule out a generic issue before adding a platform or host rule.

The [generic mirror policy](../src/grab/mirror_policy.py) owns offline reveal and static carousel hooks. These run through shadowdriver's named pre-capture hook and are not platform contributions.

## Composition

The [registry](../src/grab/site/registry.py) resolves contributions in this order:

1. generic grab defaults;
2. detected platform;
3. exact-site override;
4. explicit CLI and configuration values.

Contributions have stable IDs, tiers, reasons, and content hashes. Resolved policy hashes and contributors are recorded with page attempts. Conflicting scalar values at the same tier fail explicitly; additive definitions deduplicate by ID and reject different definitions that reuse an ID.

Platform detection uses successful rendered markup. The frozen Substack and Shopify fixtures exercise paired platform markers. If detection changes a material capture setting, the seed can be recaptured once under the resolved policy.

The Shopify policy filters `/cdn/shopifycloud/checkout-web/` because those accelerated-checkout bundles cannot provide checkout behavior in a JavaScript-free mirror. The same path is removed during HTML rewriting and filtered at the asset queue boundary.

## Adding policy

Add a rule only with a focused fixture and replay evidence. Put it in the narrowest owner above, use a typed contribution, and verify both the intended fixture and unrelated captures. Exact-site rules should explain why a platform rule would be unsafe.
