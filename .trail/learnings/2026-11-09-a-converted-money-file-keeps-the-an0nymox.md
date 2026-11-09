---
title: "A converted Money file keeps the Money password, and backups follow every password change"
author: An0nymoX
date: 2026-11-09
branch: main
cost: { minutes: 33, tokens: 683395 }
id: l-29e47514
scope: repo
status: active
src: agent
touches:
  - app/src/doc.rs
  - app/src/i18n_fr.txt
  - app/src/views/performance.rs
  - crates/mny-model/src/performance.rs
  - crates/mny-model/tests/performance.rs
  - README.md
  - app/src/app.rs
  - crates/mny-model/src/store.rs
  - crates/mny-model/tests/store.rs
  - docs/FORMAT.md
---

## Decided
- Converting a password-protected Money file writes the new file already encrypted, with a key derived from the password typed to open the Money file. Only the derived key is kept in memory, never the password.
- Setting, changing or removing a password rewrites every backup the old key (or no key) can open. Backups sealed with an even older password cannot be opened and stay as they are.
- If key derivation fails, opening fails with an error. Silently falling back to an unencrypted conversion is not acceptable.

## Tried and ruled out
- Converting first and then opening the "Protect this file" dialog: the unencrypted file would already be on disk, and overwriting it does not erase the old blocks.
- Keeping the Money password in memory until Convert: a longer-lived secret than a derived key, for no gain.

## Watch out
- Any new code that writes the file outside the autosave must first wait for a running background save. Otherwise a late save can land after it, with the old key or even unencrypted.
- Files converted before this change are still unencrypted. The user has to set a password once to encrypt them and their backups.

In the code: Doc::keep_money_key / Doc::convert_to / Doc::set_password (app/src/doc.rs), store::reseal_backups and Sealer::unseal (crates/mny-model/src/store.rs), finish_save(true) before save_as and set_password.
