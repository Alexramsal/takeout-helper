# Public beta preparation
Branch: `feature/takeout-helper-core` · Delivery: local preparation until GitHub access and visibility are confirmed.
Checks: public-history review, documentation readback, locked release builds, artifact smoke checks.

## Specs

- S1: “Preparar repo a público, sacar releases beta”. Prepare public-facing project files and a local beta candidate; public history and authenticated remote operations require confirmation.
- S2: “indicar que farte testearse en mac y windows”. Distinguish native GUI checks from CI evidence.
- S3: “Descripción de repo profesional preparada para ser mantenible por usuarios de github”. Provide English project description and contributor guidance.

## Tasks

- [ ] T1 S1/S2/S3: Public README, license, contributor guide, and beta notes; inline.
- [ ] T2 S1: Build and verify Linux beta candidate; inline; Risk: item 5 (release artifacts).
- [ ] T3 S1: GitHub visibility and prerelease; blocked until explicit remote access and history decision.

## Log

L1: Preparar repo a público, sacar releases beta, y indicar que farte testearse en mac y windows, Descripción de repo profesional preparada para ser mantenible por usuarios de github

L2: Local history contains author email metadata. A pattern-based scan found zero common key/token matches in 32 reachable commits and 183 unique blobs; this is not an exhaustive secret audit. Untracked Pencil and preview artifacts are excluded. No remote access attempted.

L3: Public README, Apache 2.0 license, contributor guide, and `docs/beta-testing.md` prepared. Both Node UI checks and `git diff --check` passed. Linux release build and smoke checks are pending in worker session `ses_dc8746983ffezWcXJGMvNwnnlu`. The proposed tag is `v0.1.0-beta.1`; no remote mutation or tag has been run.
