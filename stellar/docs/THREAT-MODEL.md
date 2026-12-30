# Cross Mesh Ingress — Stellar XLM delivery: STRIDE Threat Model

> The latest version of this document is maintained online at
> [github.com/lightsail-network/crossmesh-ingress-contracts — stellar/docs/THREAT-MODEL.md](https://github.com/lightsail-network/crossmesh-ingress-contracts/blob/main/stellar/docs/THREAT-MODEL.md).
> The EVM half of the product — deposit addresses, CCTP burn, fees — has its own model in
> [`docs/THREAT-MODEL.md`](../../docs/THREAT-MODEL.md); this document starts where that one ends, with USDC
> arriving on Stellar.

## Scope

- **In scope (the audit target):** `Vault` (`contracts/vault`, one stateless instance per user) and
  `VaultFactory` (`contracts/vault-factory`, one per network), together with `crossmesh-interfaces`
  (`packages/interfaces`), the types and client traits compiled into both — all as built by the pinned
  toolchain and released by `.github/workflows/stellar-release.yml` (Appendix A).
- **Parties:** _Cross Mesh_ holds the factory admin key and the relayer keys and runs the backend that
  derives addresses. _Integrators_ obtain deposit addresses through its API and hand them to _users_ (the
  vault owners). Neither party is trusted with principal.
- **Fillers are out of scope and modeled as arbitrary code.** The filler is a per-call argument chosen by
  the relayer. `AquariusFiller` (`contracts/aquarius-filler`) is the launch adapter and ships in this
  repository, but neither it nor any later filler is part of the audit target. The property the audit is
  asked to confirm is that **the vault's guarantees hold for an arbitrary `filler` address, including one
  written by an attacker** (Elevation.3): a hostile filler is a special case of a hostile relayer, never a
  new trust tier.
- **Also out of scope:** the Cross Mesh backend and relayer software, the custody of the admin and relayer
  keys, and the Aquarius router and pools behind the launch filler (all adversarial); Reflector's price
  feed (**the one trusted dependency the design accepts**, Tamper.5); Circle's `CctpForwarder` and its
  issuer powers over USDC, and the Stellar protocol with its native-XLM and USDC asset contracts (trusted
  platform). The EVM contracts that get the USDC here are covered by their own model.
- **What this model demonstrates.** With the relayer, the admin and the filler all adversarial, the four
  invariants of the design (`DESIGN.md` §6) hold: **I1** USDC leaves a vault only through `swap` (to the
  filler, in an invocation that must return XLM) or `withdraw` (to the owner); **I2** XLM leaves a vault
  only to the owner; **I3** a vault's code and owner are fixed and nothing is upgradable; **I4** every
  `swap` delivers at least `max(min_out, floor)`. The floor uses the USDC/USD price divided by the XLM/USD
  price, discounted by `discount_ppm`. Code caps each price's age at 900 s and the discount at 10 %.
  **The owner is protected at the oracle rate less that discount.** A swap sells the USDC to the
  relayer-chosen filler. The XLM payout goes only to the owner. Its value relative to the live market
  also depends on movements in both prices since their respective observations (Elevation.1).

---

## 1. What are we working on?

A depositor sends USDC on an EVM chain to an ordinary deposit address whose committed Stellar recipient is
a **vault**: a tiny, stateless, non-upgradable Soroban contract at an address derived from the user's own
Stellar address (`salt = sha256(owner strkey)`, deployer = the immutable `VaultFactory`). Circle's
`CctpForwarder` mints the USDC into the vault — deployed or not — in its own, permissionless transaction.
Later, in a second transaction, a Cross Mesh relayer calls `VaultFactory.swap`, which deploys the vault if
needed and calls `Vault.swap`: the vault hands the USDC to the relayer-chosen filler, verifies **by its own
XLM balance** that at least `want = max(min_out, floor)` came back, and pays its **entire** XLM balance to
the owner, creating the owner's account if it does not exist (CAP-0073). The only other exit is
`Vault.withdraw`, signed by the owner, which returns the whole balance of any token unchanged.

Two things make the design small enough to reason about:

- **The vault stores nothing.** Every call passes `owner` and `factory` as arguments and the vault checks
  that `(factory, sha256(owner))` derives to its own address (`NotThisVault`). A match proves both who
  deployed it and who owns it; there is no constructor, no instance storage, no admin and no upgrade
  path. The configuration arrives with each `swap` from the factory, which is the only party allowed to
  call it.
- **The factory is immutable except for three knobs.** `VaultConfig` — USDC and XLM asset contracts, the
  vault code hash, the oracle and its asset identifiers, `max_price_age`, `min_delivery` — is fixed at
  construction. The admin can add and remove relayers, move `discount_ppm` up to the code-fixed
  `DISCOUNT_CAP_PPM` (10 %), and hand over the admin role with the new admin's signature. Nothing else.

There is no pause switch: disabling every relayer halts swaps, and nothing can halt `withdraw`.

### Components

| Element (DFD type) | Role |
|---|---|
| User / vault owner (external entity) | Receives XLM; may `withdraw` USDC (or any token) once able to sign; may `deploy` their own vault |
| Cross Mesh backend + integrator SDK (external entity) | Derive the vault address from the owner strkey and commit it as the EVM deposit address's recipient; **untrusted for principal** |
| Relayer hot keys (external entity) | Enabled in the factory's relayer set; the only callers of `VaultFactory.swap`; choose timing, the amount per call (partial amounts allowed), filler, `min_out` and route |
| Factory admin (external entity) | Governance over the relayer set and `discount_ppm` (≤ cap); two-party handover |
| `VaultFactory` (process + data store) | Immutable `VaultConfig`; `vault_address` / `deploy` (permissionless); `swap` (relayer-only); the only caller of `Vault.swap`. Storage: admin, config, discount override, relayer flags |
| `Vault` (process) | Stateless per-owner contract: `swap` (factory-only, oracle-bounded, filler-agnostic) and `withdraw` (owner-only) |
| Filler — `AquariusFiller` or any other (external process, **arbitrary code**) | Receives `amount_in` USDC from the vault and must return XLM to it within the same invocation; chosen per call by the relayer; out of scope |
| Aquarius router + pools (external process) | The launch venue behind `AquariusFiller`; reached only through a filler |
| Reflector Pulse feed (external process, trusted dependency) | SEP-40 `lastprice` for XLM and USDC against USD; defines the floor |
| Circle `CctpForwarder` + USDC SAC (external process) | Mints USDC into the vault (`mint_and_forward`, permissionless); Circle keeps its issuer powers over USDC |
| Native XLM SAC / Stellar protocol (external process) | Account creation on XLM transfer (CAP-0073); re-entry prohibition; rent and TTL rules |

### Data flow diagram

```mermaid
flowchart TB
    subgraph Z1["Zone A — User (untrusted)"]
        U["Vault owner\nG / M / C address"]
    end
    subgraph Z2["Zone B — Cross Mesh backend + integrators (UNTRUSTED for principal)"]
        BE["Backend → integrators\nvault derivation + strkey validation"]
    end
    subgraph Z4["Zone D — Cross Mesh keys (bounded by code-fixed caps)"]
        REL["Relayer hot keys\n(factory relayer set)"]
        ADM["Factory admin\n(two-party handover)"]
    end
    subgraph Z3["Zone C — AUDIT SCOPE (stellar/, Soroban)"]
        F(["VaultFactory\nstore: admin, config, discount, relayers"])
        V(["Vault (per owner)\nno storage"])
    end
    subgraph Z6["Zone F — Fillers (ARBITRARY CODE, relayer-chosen, out of scope)"]
        FL(["AquariusFiller · any future filler"])
        AQ(["Aquarius router + pools"])
    end
    subgraph Z5["Zone E — Trusted dependencies"]
        ORC(["Reflector Pulse feed\n(the single trust point)"])
        SF(["Circle CctpForwarder + USDC SAC"])
        XLM(["Native XLM SAC / protocol"])
    end
    EVM["EVM deposit address\n(docs/THREAT-MODEL.md)"]
    R["Owner's Stellar account\n(created if missing)"]

    BE <-. "1- derive offline; MUST\ncross-verify (vault_address)" .-> F
    BE -- "1- deposit address committed\nto the vault strkey" --> U
    U -- "2- USDC on the EVM chain" --> EVM
    EVM -- "3- CCTP burn → attestation →\nmint_and_forward (anyone)" --> SF
    SF -- "3- USDC into the vault\n(deployed or not)" --> V
    REL -- "4- swap(relayer, owner, amount?,\nfiller, min_out, data)" --> F
    F -- "4- deploy if absent,\n5- Vault.swap(…, config)" --> V
    V -- "5a- lastprice(XLM), lastprice(USDC)\nfresh, positive" --> ORC
    V -- "5b- transfer amount_in USDC,\nfill(vault, …, want, data)" --> FL
    FL -- "6- swap_chained(route, out_min = want)" --> AQ
    AQ -- "6- XLM" --> FL
    FL -- "6- ≥ want XLM back to the vault\n(vault checks its OWN balance)" --> V
    V -- "5c- entire XLM balance\nto the owner" --> R
    U -. "7- withdraw(owner, factory, token):\nwhole balance, owner-signed" .-> V
    ADM -- "8- set_relayer / set_discount (≤ cap)\n/ set_admin (two-party)" --> F
    U -. "9- deploy(owner) — anyone" .-> F

    style Z3 fill:#e8f1fb,stroke:#2b6cb0,stroke-width:2.5px
    style Z1 fill:#fdf0ee,stroke:#c05621
    style Z2 fill:#fdf0ee,stroke:#c05621
    style Z6 fill:#fdf0ee,stroke:#c05621
    style Z4 fill:#fdf6e3,stroke:#b7791f
    style Z5 fill:#eef7ee,stroke:#276749
    style R fill:#ffffff,stroke:#333
    style EVM fill:#ffffff,stroke:#333
```

Zone colors encode the trust stance: **blue = the audited contracts**, red = adversarial actors — the
fillers deliberately among them —, amber = Cross Mesh keys (bounded by code-fixed caps), green = trusted
dependencies. The owner's account sits outside every zone: delivery there is the end state this model
protects.

Numbered flows (threats in §2 reference these):

1. Cross Mesh's backend derives the vault address for the owner strkey — `salt = sha256(ascii(owner))`,
   deployer = `VaultFactory`, network passphrase in the preimage — and **cross-verifies it against the
   on-chain `VaultFactory.vault_address(owner)`**, then commits that vault's `C…` strkey as the recipient
   of an ordinary EVM deposit address and issues the address to the integrator.
2. The user sends USDC to the deposit address on the EVM chain; the EVM model takes it from there
   (flush, CCTP burn, attestation).
3. Anyone submits `mint_and_forward` to Circle's `CctpForwarder`, which transfers the USDC to the vault
   address — whether or not the vault is deployed. No contract in this repository takes part.
4. A relayer calls `VaultFactory.swap(relayer, owner, amount?, filler, min_out, data)`. The factory
   verifies the relayer's signature and enabled status, deploys the vault if absent, resolves
   `amount = None` to the vault's whole USDC balance, and calls `Vault.swap` with its own config.
5. `Vault.swap` checks that `(factory, sha256(owner))` derives to its own address and that the factory is
   the direct invoker, re-checks the config bounds, **(5a)** reads both prices from Reflector and sets
   `want = max(min_out, floor)` (≥ `min_delivery`), **(5b)** transfers `amount` USDC to the filler, calls
   `fill`, and requires its own XLM balance to have grown by at least `want`, and **(5c)** transfers its
   entire XLM balance to the owner, creating the account if needed. Any failure reverts everything, the
   USDC transfer included.
6. Inside `fill` the filler does whatever it does; the launch adapter swaps through Aquarius with
   `out_min = want`. The vault neither reads nor trusts any of it.
7. Escape hatch: the owner calls `Vault.withdraw(owner, factory, token)` at any time before a swap settles
   the vault and receives the whole balance of `token` — normally the USDC that has not been swapped. No
   destination, no amount.
8. Governance: the admin calls `set_relayer`, `set_discount` (rejected above the cap) or `set_admin`
   (which the new admin must also sign).
9. Side flow: anyone may call `VaultFactory.deploy(owner)`; it is idempotent and deploys the fixed code at
   the derived address. The operator keeps the factory, the filler and the three code entries alive with
   `ExtendFootprintTTL` operations; no contract extends TTLs itself.

### Data entities

| Entity | Where it lives | Integrity anchor |
|---|---|---|
| USDC (the owner's deposit) | Vault balance in the USDC SAC (flows 3–5, 7) | Leaves only via `swap` (to the filler, in an invocation that must return at least `want` XLM or revert) or `withdraw` (to the owner); no entrypoint lets a caller choose a payout destination |
| XLM proceeds | Vault balance in the native SAC, transiently (flows 5c, 6) | The vault pays its entire balance to the owner derived from its own address; the filler's output is measured, not reported |
| Owner ↔ vault binding | Protocol address derivation (flows 1, 5, 7) | `(factory, sha256(owner))` must derive to the vault's address on every call; no stored owner to tamper with; verifiable offline and via `vault_address` |
| `VaultConfig` | Factory instance storage (flows 4–5) | Set once in the constructor with mis-wiring checks; only `discount_ppm` is mutable, ≤ `DISCOUNT_CAP_PPM`; the vault re-checks the bounds on every `swap` |
| Relayer set, admin | Factory instance storage (flows 4, 8) | Admin-only setters, every change emits an event; `set_admin` needs both signatures |
| Oracle price records | Reflector contract (flow 5a) | Both records must exist, be positive, not be from the future (60 s skew) and be at most `max_price_age` old (≤ 900 s) |
| Route `data`, `min_out`, `amount`, `filler` | Relayer's call arguments (flows 4–6) | Opaque or bounded: `want ≥ floor` regardless of `min_out`; `amount ≤ balance`; the filler is arbitrary by design; `data` never reaches the vault's logic |

### Trust boundaries

| # | Boundary | Trust stance |
|---|---|---|
| TB1 | User ↔ integrator ↔ Cross Mesh backend (flow 1) | **Untrusted.** A lying address distributor is a residual path to principal loss (Spoof.1), as on the EVM side |
| TB2 | Anyone ↔ `deploy`, anyone ↔ `mint_and_forward` (flows 3, 9) | Permissionless by design; harmless because code, owner and destination are fixed |
| TB3 | Relayer ↔ `VaultFactory.swap` (flow 4) | Semi-trusted: may _time_ settlements, split them into partial amounts, and pick the filler (the USDC's buyer) and `min_out`; bounded by the oracle floor; cannot redirect the XLM payout or avoid the floor |
| TB4 | Admin ↔ factory setters (flow 8) | Semi-trusted: bounded by code-fixed caps; cannot touch the config beyond `discount_ppm`, nor any vault |
| TB5 | Vault ↔ filler (flows 5b, 6) | **Adversarial.** Arbitrary code receives the USDC; the vault's guarantees do not depend on it (Elevation.3) |
| TB6 | Vault ↔ Reflector (flow 5a) | **Trusted dependency.** The vault checks freshness and positivity. An incorrect but fresh price can pass both checks (Tamper.5) |
| TB7 | Contracts ↔ Stellar protocol and SACs (flows 3, 5c, 7) | Trusted platform: Circle's issuer powers over USDC apply to every holder; CAP-0073 account creation; host re-entry prohibition; rent |
| TB8 | EVM contracts ↔ this system (flows 2–3) | Covered by `docs/THREAT-MODEL.md`; this model assumes only that USDC can arrive at a vault address |

---

## 2. What can go wrong?

STRIDE applied per flow. IDs below are referenced by the remediations in §3.

### Spoofing

| ID | Threat (flow) |
|---|---|
| Spoof.1 | A compromised/hostile distributor issues a deposit address committed to a vault derived from the **attacker's** owner; the XLM goes to the attacker (flow 1) |
| Spoof.2 | A non-relayer, or someone naming a relayer they do not control, calls `VaultFactory.swap` (flow 4) |
| Spoof.3 | Something other than the deploying factory calls `Vault.swap`, or a call names a different `owner`/`factory` pair to make the vault pay someone else (flow 5) |
| Spoof.4 | Someone other than the owner calls `withdraw`, or claims a muxed owner's funds (flow 7) |
| Spoof.5 | An attacker pre-deploys or front-runs a victim's vault with other code or another owner (flow 9) |

### Tampering

| ID | Threat (flow) |
|---|---|
| Tamper.1 | Change a vault's owner or code after its address was issued (flows 1, 5, 7) |
| Tamper.2 | Feed `Vault.swap` a forged `VaultConfig` — another oracle, other asset contracts, a discount above the cap — or deploy a look-alike vault from a hostile factory (flow 5) |
| Tamper.3 | The admin raises `discount_ppm` beyond what users verified (flow 8) |
| Tamper.4 | The relayer pushes the deliverable down with `min_out = 0`, a tiny `amount`, or a hostile route; or a third party front-runs or sandwiches the swap on the venue, taking the surplus above `want` or pushing the output below it (flows 4–6) |
| Tamper.5 | The oracle record is stale, from the future, zero, negative, or wrong but fresh; or USDC de-pegs (flow 5a) |

### Repudiation

| ID | Threat (flow) |
|---|---|
| Repudiate.1 | A dispute over the rate at which a swap was executed cannot be settled from public data (flow 5) |
| Repudiate.2 | A dispute over whether a vault was deployed, which relayers were enabled, or when the discount changed (flows 8, 9) |

### Information disclosure

| ID | Threat (flow) |
|---|---|
| Info.1 | The owner ↔ vault ↔ deposit-address linkage is publicly enumerable (derivation, `Deployed` and `Swapped` events), deanonymizing users (flows 1–5) |

### Denial of service

| ID | Threat (flow) |
|---|---|
| DoS.1 | No swap ever happens: the relayer goes offline, every relayer is disabled, or a relayer serves every owner but this one — selective censorship (flow 4) |
| DoS.2 | Reflector stalls, drops an asset, or is paused; `swap` cannot compute a floor (flow 5a) |
| DoS.3 | The filler or its venue is broken, hostile, or exceeds the transaction's resource limits; `swap` fails (flows 5b, 6) |
| DoS.4 | The owner cannot `withdraw`: a G/M account that does not exist yet or holds no USDC trustline (flow 7) |
| DoS.5 | A remainder below `min_delivery` — a tiny deposit or the tail of a partial batch — cannot be swapped on its own (flow 5) |
| DoS.6 | Rent: a vault instance, the factory, or a code entry is archived (flow 9) |
| DoS.7 | Circle pauses its forwarder, or freezes or claws back the vault's USDC (flow 3) |
| DoS.8 | A malformed or unusable owner is committed: a strkey the factory rejects, a C owner that cannot authorize or cannot use XLM, or a custodial address that credits deposits only by memo (flows 1, 5c, 7) |
| DoS.9 | A wrong value in the immutable `VaultConfig` — an impostor asset contract, a wrong oracle asset id — is latched at construction (flow 8, Appendix A) |
| DoS.10 | USDC is mis-sent to the factory or to a filler, which have no exit for it (flows 3, 6) |

### Elevation of privilege

| ID | Threat (flow) |
|---|---|
| Elevation.1 | A compromised relayer key abuses `swap`, including by settling a vault ahead of the owner's pending `withdraw` — forced conversion (flows 4, 7) |
| Elevation.2 | A compromised admin key abuses `set_relayer`, `set_discount`, `set_admin`, alone or together with a relayer — the combined worst case (flows 4, 8) |
| Elevation.3 | **A hostile filler** keeps the USDC, pays short, reports an inflated output, re-enters the vault, borrows the vault's authorization to pull more, or redirects the XLM (flows 5b, 6) |
| Elevation.4 | A third party gains something over a vault through the permissionless `deploy` or `mint_and_forward`, or by donating tokens to it (flows 3, 9) |

---

## 3. What are we going to do about it?

Every treatment below is **implemented in the contracts and tested** unless marked _risk accepted_ or
_operational_ — the latter are controls that Cross Mesh's backend, deployment or operations must enforce,
outside the audited code. The tests behind each treatment are listed in Appendix B.

### Spoofing

- **Spoof.1.R.1** — A vault address is protocol math over public inputs — the factory address, the
  network passphrase and `sha256` of the owner strkey's ASCII bytes (`DESIGN.md` §4) — so anyone can
  recompute it fully **offline**. `VaultFactory.vault_address(owner)` is the on-chain reference and rejects
  malformed strkeys; the verify SDK implements the same derivation, locked by a shared test vector.
  _Operational:_ **integrators MUST cross-verify every address they hand out:** the vault derived from the
  user's own address must match the recipient committed in the EVM deposit address (`recipient()` there),
  and both must match the offline derivation.
- **Spoof.1.R.2** — A user can verify before funding: derive their vault from their own strkey, compare it
  with the deposit address's committed recipient, and read `vault_address` on the canonical factory.
- **Spoof.1.R.3** — _Risk accepted (residual):_ on-chain code cannot detect a poisoned address — it is a
  _valid_ vault, just not the user's. Correctly derived addresses already issued are unaffected by any
  later distributor compromise.
- **Spoof.2.R.1** — `VaultFactory.swap` calls `relayer.require_auth()` and then checks the relayer set
  (`NotRelayer`): naming a relayer without its signature fails at the host, and a signature from an
  address that is not enabled fails in the contract. The vault itself never checks relayers — it accepts
  `swap` from the factory alone (Spoof.3), so the relayer set is enforced in exactly one place.
- **Spoof.3.R.1** — `Vault.swap` and `Vault.withdraw` begin with `require_this_vault`: `(factory,
  sha256(owner))` must derive to the vault's own address, else `NotThisVault`. A different owner or a
  different factory produces a different address, so the pair cannot be swapped out for one that pays
  someone else; a match proves both who deployed the vault and who owns it (anything else is a hash
  collision). `swap` additionally calls `factory.require_auth()`, which the factory satisfies only as the
  direct invoker (it has no `__check_auth` and issues no sub-invocation authorizations), so neither a
  relayer nor the filler nor anyone else can call the vault directly.
- **Spoof.4.R.1** — `withdraw` requires the owner's authorization on the address parsed from the committed
  strkey: for a G owner the account signs, for an M owner the underlying G account signs, for a C owner
  the contract authorizes via `__check_auth` or by invoking directly. The destination is that same owner;
  there is no destination parameter. Every case is tested under the host's real authorization rules, with
  no mocking.
- **Spoof.5.R.1** — Deployment is permissionless _and harmless_: only the factory can deploy at the derived
  address (it is the deployer in the preimage), the code is the factory's immutable `vault_wasm_hash`,
  there are no constructor arguments, the owner is fixed by the salt, and `deploy` is idempotent. A
  pre-deployed vault is the vault.

### Tampering

- **Tamper.1.R.1** — There is nothing to change: the vault has no storage, no admin and no upgrade path;
  its owner is an input to its own address; its code is `ContractExecutable::Wasm(vault_wasm_hash)` from
  an immutable factory field. Changing the vault code means a new factory and therefore new vault and
  deposit addresses — never a change under an issued address (I3).
- **Tamper.2.R.1** — The config reaches a vault only through `Vault.swap`, which only the deploying factory
  can call (Spoof.3), and the factory passes its own stored config with the current discount applied.
  Both contracts use `VaultConfig::is_valid`. The vault checks it before calling either token or the
  oracle. It requires `discount_ppm ≤ 10 %`, `0 < max_price_age ≤ 900 s`, `min_delivery > 0`, distinct
  addresses for the two tokens and oracle, and distinct oracle asset identifiers (`InvalidConfig`).
- **Tamper.2.R.2** — A hostile factory can deploy vaults with any config it likes, but only at addresses
  derived from _itself_: the identity check binds every vault to its deploying factory, so no look-alike
  can stand in for a vault derived from the canonical factory. _Operational:_ addresses are issued only for
  the canonical factory of each network, verified after deployment (Appendix A).
- **Tamper.3.R.1** — `set_discount` is admin-only and refuses anything above `DISCOUNT_CAP_PPM`
  (`AboveCap`); the cap is a constant of the released wasm, not a deployment parameter, and the factory
  constructor rejects a starting value above it too. The worst case any user has to verify is the cap:
  10 % below the oracle price. Every change emits `DiscountSet`.
- **Tamper.4.R.1** — `min_out` is the relayer's own, _additional_ floor: the effective requirement is
  `want = max(min_out, floor)`, so `min_out = 0` falls back to the oracle floor and can never lower it, and
  `want` must also reach `min_delivery` (`BelowMinDelivery`). `amount` must be positive and at most the
  balance (`InvalidAmount`, `InsufficientBalance`); a partial amount is a batch, and the remainder stays in
  the vault for its owner. `data` is opaque to the vault; the worst a route can do is deliver less than
  `want`, which reverts. A surplus above `want` may be kept by the filler or the venue (Elevation.3.R.5)
  or, if forwarded, goes to the owner too.
- **Tamper.4.R.2** — A third party on the venue is held to the same floor: an attack that pushes the
  output below `want` only makes the swap revert for a retry, and one that takes the surplus above `want`
  takes what Elevation.1 already concedes to the relayer. Stellar applies a ledger's transactions in a
  pseudo-random order, so same-ledger sandwiching is not reliably available; cross-ledger front-running
  of a visible route remains. _Risk accepted (residual):_ the relayer limits the surplus by setting
  `min_out` from a live quote and swapping promptly after it.
- **Tamper.5.R.1** — Both records are validated: present, `price > 0`, `timestamp ≤ now + 60 s` (a record
  from the future is a broken feed, not a fresh price) and `now − timestamp ≤ max_price_age`, with
  `max_price_age` configured at 420 s against a 5-minute feed and capped at 900 s in code. The floor uses
  checked arithmetic and fails closed on overflow (`Overflow`). Reading the USDC price too, from the same
  feed, means a de-peg lowers the floor instead of freezing swaps.
- **Tamper.5.R.2** — _Risk accepted._ A **wrong but fresh** price can pass every check. An honest
  relayer can set `min_out` from a live quote, but a hostile relayer can set it to zero. If the feed is
  wrong and the relayer is hostile, there is no independent market-price guarantee.
  The feed is Reflector's CEX-aggregate feed rather than its
  Stellar-DEX feed, because the latter prices the exact pair but can be moved for a 5-minute window with
  far less capital. The oracle address and asset identifiers are immutable in the factory config, so users
  verify them once, as they verify fee caps on the EVM side.

### Repudiation

- **Repudiate.1.R.1** — `Swapped` publishes `owner`, `owner_strkey`, `relayer`, `filler`, `amount_in`,
  `amount_out` (measured), `paid_out` (everything forwarded, including any XLM the vault held before),
  `floor`, `want`, the two oracle prices used and the `discount_ppm` in force — the inputs of the floor
  formula, so the event alone lets anyone recompute `floor` and judge the rate after the fact. It also
  carries the oracle timestamp of each price, which with the ledger close time gives the age of both
  observations at settlement. `Withdrawn` publishes the token and amount returned.
- **Repudiate.2.R.1** — `Deployed` (the factory keeps no registry; this event is the index), `RelayerSet`,
  `DiscountSet` and `AdminSet` are emitted on every state change; the deterministic derivation lets anyone
  re-prove an owner–vault binding at any time.

### Information disclosure

- **Info.1.R.1** — _Risk accepted (by design):_ the derivation is intentionally public — transparency is
  what lets users verify their vault (Spoof.1.R.2). No secrets exist in contract state; privacy-sensitive
  integrators must handle the linkage off-chain.

### Denial of service

- **DoS.1.R.1** — The escape hatch needs no Cross Mesh key: anyone may `deploy` the vault (flow 9), and the
  owner may `withdraw` the USDC at any time before a relayer settles the vault; `withdraw` involves neither
  the relayer set, nor the oracle, nor a filler. Operator absence delays conversion, never strands funds.
  The same holds for an owner whom a relayer singles out and never serves; the admin can also enable more
  relayers, and an ignored vault loses nothing — the USDC stays and nothing accrues against it. Once a
  swap has settled, the owner holds XLM at no less than the floor — the product's promise, not a loss
  (Elevation.1.R.2).
- **DoS.1.R.2** — _Risk accepted (residual):_ a user whose account does not exist yet cannot sign a
  `withdraw` until someone funds the account with a couple of XLM — the position every new user is in with
  the USDC product too; the swap path exists precisely to do that for them. If Cross Mesh disappears,
  anyone can activate the account and the user withdraws.
- **DoS.2.R.1** — A stopped or incomplete feed fails the age or presence checks and `swap` reverts cleanly
  (`OracleStale`, `OracleUnavailable`); the USDC stays in the vault for a retry and `withdraw` is
  unaffected. There is no override: a relayer cannot bypass the floor while the feed is down, which is the
  intended failure mode — halting is safer than converting blind. _Risk accepted:_ a permanently
  discontinued feed halts swaps permanently under this factory; a new factory would be needed
  (`DESIGN.md` §7).
- **DoS.3.R.1** — A failing filler fails only its own transaction; nothing is moved and the USDC stays for a
  retry. The filler is a per-call argument, so the relayer switches venue with no governance action — this
  is also how adapters are retired and how future fillers are added, with no change to the audited
  contracts. Resource exhaustion by a long route is the relayer's own transaction failing.
- **DoS.4.R.1** — By design: a G/M owner without an account or USDC trustline cannot receive USDC, and the
  vault fails cleanly at the token level rather than silently. Delivery for such users is the `swap` path,
  which pays XLM and creates the account. A C owner needs neither account nor trustline. _Risk accepted:_
  an M owner cannot withdraw a third-party token whose `transfer` does not accept a muxed destination;
  USDC and XLM do accept it, and such a token does not affect them.
- **DoS.5.R.1** — `min_delivery` (2 XLM: the account reserve, one trustline and fees) exists so that a
  created account is usable; it is checked on `want`, so an amount too small to reach it cannot be swapped
  alone (`BelowMinDelivery`). Separately, the network refuses to create an account below its own minimum
  balance, so even a misconfigured `min_delivery` cannot produce an unusable account. _Risk accepted:_
  such a remainder waits for the next deposit, or for the owner's `withdraw`; the relayer should swap whole
  balances (`amount = None`), which keeps remainders from arising.
- **DoS.6.R.1** — The vault stores nothing, so its ledger footprint is a bare instance entry (a code hash),
  and the factory keeps no per-vault registry. **No contract extends TTLs from inside a call**: that would
  also extend the shared code entry and put a large, unpredictable rent bill on a random user's
  transaction. _Operational:_ the operator keeps the factory instance, the filler and the three code
  entries alive with `ExtendFootprintTTL` operations (Appendix A). An archived vault instance loses nothing
  — balances live in the asset contracts — and is restored by the next transaction that touches it, a
  `withdraw` included, provided the transaction lists it in its restore footprint, which RPC simulation
  fills in. _Risk accepted:_ if the operator stops extending TTLs, the first transaction after archival
  pays the restoration.
- **DoS.7.R.1** — _Risk accepted (trusted dependency):_ Circle's forwarder being paused delays the mint;
  Circle's issuer powers — freezing a balance and, if its issuer flags allow, clawing it back — are the
  powers it has over every USDC holder today and apply to a vault like to any account. Circle cannot touch
  XLM or send USDC anywhere. The vault adds no admin recovery path, which is what keeps principal out of
  every key's reach.
- **DoS.8.R.1** — `vault_address` and `deploy` use the host's strkey parser, which also recognizes W
  addresses from Protocol 30. _Operational._ Address issuers must validate the G, M or C owner as the
  verify SDK does before cross-checking `vault_address` (flow 1). Even a valid owner may be unable to
  use the funds. Issuers must screen for these cases (Appendix A).
  A C owner that can neither call `withdraw` nor implement `__check_auth` cannot recover its USDC.
  A contract that cannot use XLM loses the payout. A custodian that relies on a memo cannot attribute
  the payment to its G address because the owner cannot attach a memo to the transfer. Use the
  custodian's M address only if it credits contract payments using the muxed ID in the transfer event.
- **DoS.9.R.1** — In addition to the checks in Tamper.2.R.1, the constructor requires `xlm` to be
  the native asset contract of the current network and rejects the factory's own address as admin, token or
  oracle. Distinct identifiers can still be reversed, and the contract cannot distinguish the canonical
  USDC contract or feed from a plausible impostor.
  _Operational:_ the deployment script reads back every code hash and configuration value after deploying
  and offers the same check without a key (`verify`), and an address is issued for a network only after
  that verification (Appendix A). _Risk accepted:_ `VaultConfig` is permanent — a wrong value cannot be
  corrected without a new factory, which moves every vault and deposit address; an uncorrected factory is
  simply never issued addresses.
- **DoS.10.R.1** — _Risk accepted (residual):_ the factory has no function that moves tokens, and the launch
  filler serves vault code only, so tokens mis-sent to either are unspendable. Only vault addresses are
  ever committed as recipients, so no protocol flow can mis-route there; the mis-sender has no on-chain
  claim.

### Elevation of privilege

- **Elevation.1.R.1** — A relayer chooses timing, batch size, filler and `min_out`. It can choose a filler
  that pays the owner exactly the floor and retains any surplus. The discount is bounded against the
  oracle rate. The gap to a live market quote also depends on changes in USDC/USD and XLM/USD. Each
  observation must pass the age check independently (420 s by default, capped at 900 s). Their timestamps
  may differ. The relayer cannot redirect the payout or block `withdraw`. The admin can revoke each
  relayer via `set_relayer`.
- **Elevation.1.R.2** — _Risk accepted (by design):_ a swap may land before an owner's pending `withdraw`.
  An XLM-delivery address is a request for conversion; `withdraw` is the escape hatch for when conversion
  does not happen, not a right to keep the USDC. The owner is paid XLM at no less than `want`, as in
  every swap; the contracts offer no ordering between the two and the vault cannot see a pending
  `withdraw`. An owner who wants USDC on Stellar should be issued a USDC-delivery address instead.
- **Elevation.2.R.1** — Admin worst case is bounded by the code-fixed caps: it can enable relayers (which
  grants relayer tier, Elevation.1), raise the discount to 10 %, and hand over the role. It **cannot**
  change the oracle, the asset contracts, the vault code hash, `max_price_age` or `min_delivery`; cannot
  upgrade anything; cannot pause, call or drain a vault; and cannot block `withdraw`. A change of admin
  needs both parties' authorization in one call. Setting the same admin again requires the current
  admin's authorization once and leaves state and events unchanged.
- **Elevation.2.R.2** — Together with a relayer the admin reaches the ceiling of the design and no
  further: the discount part rises to the 10 % cap, the oracle-lag part is unchanged, and the owner's
  value stays above the floor — the cap, the oracle and the vault code are constants of the released
  wasm and the immutable config, and `withdraw` needs neither key. _Risk accepted:_ within that ceiling
  the conversion rate is at Cross Mesh's discretion; users verify the cap, the oracle and the vault code
  hash in the immutable factory config, as they verify fee caps in the EVM `Config` today.
- **Elevation.3.R.1 — the vault holds against an arbitrary filler.** The vault's only acceptance
  criterion is its own XLM balance: `after − before ≥ want`, else `FillShortfall`, and because Soroban
  invocations are atomic, the revert takes the USDC transfer to the filler with it. A filler that keeps the
  USDC, pays nothing, pays short, or does not implement `fill` at all ends the transaction with every
  balance unchanged. Nor can it falsify the measurement: its return value is discarded, balances live in
  the native asset contract, and `Swapped` reports the measured delta as `amount_out`.
- **Elevation.3.R.2** — The filler is granted exactly one thing: `amount` USDC, by a transfer the vault
  makes itself as the direct invoker of the token contract. The vault issues no
  `authorize_as_current_contract` entry, so there is no pending authorization for the filler to consume;
  an attempt to move the vault's remaining USDC in the vault's name fails at the host's authorization
  check.
- **Elevation.3.R.3** — The host forbids re-entry: while `Vault.swap` is on the stack, the filler cannot
  call `withdraw` or `swap` on that vault, nor the factory. Its test grants every authorization —
  including the owner's for the nested `withdraw` — so that the re-entry rule is the only thing stopping
  the call.
- **Elevation.3.R.4** — The filler cannot choose where the XLM goes: the vault pays its entire XLM balance
  to the owner derived from its own address, and anything the filler over-delivers goes there too. A
  filler that donates XLM to the vault has donated it to the owner.
- **Elevation.3.R.5** — What remains is the bound, not a hole: a filler that pays exactly `want` keeps
  whatever the venue returned above it. Since the relayer picks the filler, this is Elevation.1's bound
  restated, not a new trust tier — which is why fillers are outside the audit scope and why a new filler
  needs no change to, and no re-audit of, the vault or factory. The launch adapter's own checks (it serves
  vault code only, pre-authorizes exactly one transfer of exactly `amount_in`, and passes `want` down as
  `out_min`) protect tokens at rest on the adapter and Cross Mesh's liveness, never the vault's funds; they
  are not a security dependency of this model.
- **Elevation.4.R.1** — `deploy` gives the caller nothing (Spoof.5.R.1). Crediting USDC or XLM to the
  derived C address creates a balance in the SAC and leaves the vault instance absent. The first swap
  can still deploy the vault. Prior XLM goes to the owner with the payout and cannot count toward the
  required delta. A short fill rolls back deployment and leaves both prior balances intact.

---

## 4. Did we do a good job?

- **Is the diagram used?** Yes — the two-transaction split (flows 3 and 4–5) is why a failed swap simply
  leaves USDC in the vault and why the vault never has to pair funds with a message; the stateless vault
  (an identity check on every call instead of stored state) and the single relayer check in the factory
  (Spoof.2, Spoof.3) are decisions made against this data flow, and the implementation matches it
  one-to-one.
- **Did STRIDE surface anything new?** Working through the filler boundary (TB5) is what fixed the
  vault's stance toward fillers as _measure, never trust_: the balance-delta check, the absence of any
  sub-invocation authorization, and the whole-balance payout to a derived owner were made explicit so
  that the filler could be declared arbitrary code and taken out of the audit target. The admin-only
  `set_admin` became two-party for the same reason the EVM owner transfer is two-step. Writing down
  TB6 made Reflector's role precise: it is the one dependency the design trusts, bounded by freshness
  checks and `min_out`, and the CEX-aggregate feed was chosen over the DEX feed on that basis. Review of
  this document added `discount_ppm` to the `Swapped` event, so the floor can be recomputed from the event
  alone (Repudiate.1), replaced mocked-authorization evidence for `withdraw` with tests under the host's
  real rules (Spoof.4), and made explicit that what the design protects is the owner's value at the floor,
  not the USDC itself (Scope, Elevation.1).
- **Are the treatments adequate?** CI runs 75 tests across the three crates (40 vault, 29 factory,
  6 filler) with `cargo test --locked`, `cargo fmt --all -- --check` and
  `cargo clippy --all-targets --locked -- -D warnings`. Appendix B maps
  treatments to tests. The vault suite drives `swap` and `withdraw` against a fake filler with six
  behaviours — pay exactly `want`, pay nothing, pay short, overpay, re-enter the vault, pull extra USDC in
  the vault's name — and a fake oracle whose records can be absent, non-positive, stale or from the future.
  Owner withdrawal and admin handover tests include real signatures. The factory suite exercises lazy
  deployment through `AquariusFiller` with a mock router and real contract authorizations, and checks
  restoration after instance expiry in the host's recording mode. A shared test vector checks address
  derivation against the verify SDK.
  The earlier testnet run covered an EVM deposit, CCTP mint into an undeployed vault and a swap creating
  the owner's account. It predates the current configuration and admin checks. Repeat that flow with the
  final release artifacts and record the transaction hashes and factory configuration.
- **Will we revisit?** Yes — this is a living document. It is updated whenever the audited contracts
  change (any modification under `stellar/contracts/vault`, `stellar/contracts/vault-factory` or
  `stellar/packages/interfaces`), when a factory is deployed on a new network, when Reflector or Circle
  change the contracts this system depends on, or when a new threat or incident challenges an
  assumption recorded here. Adding a filler does **not** change this model (Elevation.3.R.5).

---

## Appendix A — Key management & deployment

The _operational_ treatments of §3 rely on the controls below. The deployment procedure and the parameters
are in `DESIGN.md` §7.

- **Keys:** one admin key per network, held cold, and relayer hot keys that are enabled and revoked per
  address with `set_relayer`. Their custody is deliberately NOT part of the security model: the code-fixed
  caps bound even a fully compromised admin and relayer (Elevation.1, Elevation.2), which is what lets
  users verify the worst case without trusting any key-management claim. Disabling every relayer is the
  halt switch for conversions; nothing halts `withdraw`.
- **Released code only:** contracts are deployed from a GitHub release — a `stellar-v<version>` tag runs
  StellarExpert's reproducible build with attestation (`.github/workflows/stellar-release.yml`).
  `vault_wasm_hash` is the hash of the released `vault.wasm` and part of the immutable config, so it fixes
  the code of every vault forever.
- **Verify before issuing addresses:** `stellar/script/deploy.py` verifies the build attestations and ends
  by reading back every code hash and configuration value; `verify --deployer G…` repeats that check with
  no key at all. A separate admin must enable any pending relayers before verification can pass.
  No deposit address is handed out for a network before its factory has passed that check
  (DoS.9), and vaults are derived only from that factory and that network's passphrase — the same owner
  has different vaults on mainnet and testnet.
- **External checks for each release.** Record the network, deployed addresses and transaction hashes
  alongside the evidence in Appendix B.
  - Read Reflector `lastprice` for `Other("XLM")` and `Other("USDC")`. Check the returned prices,
    timestamps and common scale against the intended feed.
  - Confirm the forwarder can credit USDC to an undeployed vault without a trustline.
  - Confirm a native XLM payout creates the missing owner account and respects the network minimum
    (CAP-0073).
  - For the launch adapter, confirm Aquarius `swap_chained` authorizes the user and pulls the input
    directly in the amount pre-authorized by the filler. This check covers venue compatibility.
- **Owners to refuse:** C owners that cannot authorize or cannot use XLM, and custodial G addresses that
  need a memo — the custodian's M address is the form to use (DoS.8).
- **Rent:** the operator keeps the factory instance, the launch filler and the three code entries alive
  with `ExtendFootprintTTL` operations; no contract extends TTLs itself (DoS.6). A vault's instance
  archives 120 days after it was deployed or last restored on mainnet — calling the vault does not extend
  it — and is restored by the next transaction that lists it in its restore footprint, which RPC
  simulation does automatically.

---

## Appendix B — Test evidence

The tests are in `contracts/vault/src/test.rs` and `contracts/vault-factory/src/test.rs`. Treatments that
are risk acceptances, operational controls or structural facts have no row.

| Treatment | Tests |
|---|---|
| Spoof.1.R.1 | `vault_address_matches_the_javascript_test_vector` |
| Spoof.2.R.1 | `swap_is_relayer_only_and_reaches_the_vault_through_the_factory`<br>`swap_requires_the_relayer_signature` |
| Spoof.3.R.1 | `calls_with_another_owner_or_another_factory_are_rejected_before_anything_else`<br>`swap_rejects_every_caller_but_the_factory` |
| Spoof.4.R.1 | `withdraw_accepts_a_real_signature_from_a_g_owner_and_rejects_another_key`<br>`withdraw_for_a_muxed_owner_accepts_the_base_accounts_real_signature`<br>`withdraw_by_a_custom_account_owner_runs_its_check_auth`<br>`withdraw_by_a_contract_owner_that_invokes_directly_needs_no_authorization_entry`<br>`withdraw_requires_the_owner_signature` |
| Spoof.5.R.1 | `deploy_is_deterministic_idempotent_and_initialises_the_vault`<br>`vault_address_and_deploy_accept_g_m_and_c_owners` |
| Tamper.2.R.1 | `swap_rejects_a_config_whose_discount_exceeds_its_cap`<br>`swap_rejects_an_unusable_config`<br>`swap_accepts_a_discount_and_a_price_age_exactly_at_their_caps` |
| Tamper.2.R.2 | `calls_with_another_owner_or_another_factory_are_rejected_before_anything_else` |
| Tamper.3.R.1 | `set_discount_is_admin_only_bounded_by_the_cap_and_used_by_the_next_swap`<br>`constructor_rejects_a_discount_above_the_cap` |
| Tamper.4.R.1 | `swap_creates_the_owner_account_and_pays_the_oracle_floor`<br>`swap_pays_min_out_when_it_is_above_the_floor`<br>`swap_of_a_partial_amount_leaves_the_rest_in_the_vault`<br>`swap_rejects_a_zero_or_negative_amount`<br>`swap_rejects_an_amount_above_the_balance` |
| Tamper.5.R.1 | `swap_rejects_a_missing_or_non_positive_oracle_price`<br>`swap_rejects_a_stale_oracle_price`<br>`swap_rejects_an_oracle_price_from_the_future`<br>`swap_accepts_an_oracle_record_exactly_at_the_age_limit`<br>`swap_fails_closed_when_the_floor_computation_overflows` |
| Repudiate.1.R.1 | `swap_creates_the_owner_account_and_pays_the_oracle_floor`<br>`swap_reports_the_timestamp_of_each_oracle_price`<br>`swap_forwards_an_overpayment_and_any_prior_xlm_to_the_owner`<br>`withdraw_returns_all_usdc_to_the_owner` |
| Repudiate.2.R.1 | `deploy_is_deterministic_idempotent_and_initialises_the_vault`<br>`set_relayer_and_set_admin_are_admin_only`<br>`set_discount_is_admin_only_bounded_by_the_cap_and_used_by_the_next_swap` |
| DoS.1.R.1 | `withdraw_returns_all_usdc_to_the_owner`<br>`withdraw_does_not_need_the_relayer_and_swap_does_not_need_the_owner` |
| DoS.2.R.1 | `swap_rejects_a_missing_or_non_positive_oracle_price`<br>`swap_rejects_a_stale_oracle_price` |
| DoS.3.R.1 | `swap_reverts_when_the_filler_has_no_fill_function`<br>`swap_reverts_when_the_filler_pays_short_or_nothing` |
| DoS.4.R.1 | `withdraw_fails_cleanly_without_a_trustline_or_account`<br>`withdraw_rejects_an_empty_vault`<br>`swap_creates_the_owner_account_and_pays_the_oracle_floor`<br>`swap_delivers_to_an_existing_account`<br>`withdraw_to_a_contract_owner_needs_no_trustline`<br>`withdraw_to_a_muxed_owner_needs_a_token_that_accepts_muxed_destinations`<br>`swap_delivers_to_a_contract_owner` |
| DoS.5.R.1 | `swap_rejects_a_delivery_below_the_minimum`<br>`swap_cannot_create_an_account_below_the_network_minimum` |
| DoS.6.R.1 | `deploy_swap_and_withdraw_each_restore_an_archived_vault` |
| DoS.8.R.1 | `deploy_rejects_a_malformed_owner`<br>`swap_delivers_to_the_base_account_of_a_muxed_owner` |
| DoS.9.R.1 (bounds) | `constructor_rejects_a_discount_above_the_cap`<br>`constructor_rejects_a_price_age_above_the_cap`<br>`constructor_rejects_a_zero_price_age`<br>`constructor_rejects_a_zero_min_delivery` |
| DoS.9.R.1 (native XLM) | `constructor_rejects_the_native_xlm_contract_of_another_network`<br>`constructor_rejects_another_asset_contract_as_xlm` |
| DoS.9.R.1 (assets) | `constructor_rejects_usdc_equal_to_xlm`<br>`constructor_rejects_the_usdc_contract_as_the_oracle`<br>`constructor_rejects_the_xlm_contract_as_the_oracle`<br>`constructor_rejects_identical_oracle_assets` |
| DoS.9.R.1 (factory address) | `constructor_rejects_the_factory_as_admin`<br>`constructor_rejects_the_factory_as_usdc`<br>`constructor_rejects_the_factory_as_xlm`<br>`constructor_rejects_the_factory_as_oracle` |
| Elevation.1.R.1 | the tests of Spoof.2.R.1, Tamper.4.R.1 and Tamper.5.R.1 |
| Elevation.2.R.1 | `set_relayer_and_set_admin_are_admin_only`<br>`admin_handover_requires_real_signatures_from_both_accounts`<br>`setting_the_current_admin_requires_one_authorization_and_emits_no_event` |
| Elevation.3.R.1 | `swap_reverts_when_the_filler_pays_short_or_nothing`<br>`swap_reverts_when_the_filler_has_no_fill_function` |
| Elevation.3.R.2 | `swap_reverts_when_the_filler_pulls_more_usdc_in_the_vaults_name` |
| Elevation.3.R.3 | `swap_reverts_when_the_filler_re_enters_the_vault` |
| Elevation.3.R.4 | `swap_forwards_an_overpayment_and_any_prior_xlm_to_the_owner` |
| Elevation.3.R.5 | `swap_through_the_aquarius_filler_under_real_authorization_rules` |
| Elevation.4.R.1 | `withdraw_works_for_any_token_the_vault_holds`<br>`first_swap_rolls_back_a_short_fill_then_pays_out_preexisting_xlm_on_retry` |
