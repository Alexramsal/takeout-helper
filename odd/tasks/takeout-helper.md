# Takeout Helper MVP
Objective: safe local Rust CLI for Google Photos Takeout; GUI follows the stable core.
Branch: feature/takeout-helper-core. Delivery: work-unit commits. Runner: cargo test.

## Specs
S1. "App local Rust, ligera, multiplataforma."
S2. "plan primero; no modifica."
S3. "run --copy explícito."
S4. "Nunca mover/sobrescribir por defecto."
S5. "Hashes, SQLite, reporte JSON."
S6. "Reanuda tras corte, cancelación, disco lleno."
S7. "Empareja medio + JSON."
S8. "Duplicados SHA-256; informar, no borrar."
S9. "Cronológica: YYYY/MM."
S10. "Álbumes: Albums/<nombre>/."
S11. "Ambas: biblioteca cronológica + referencias/enlaces; copias solo si no hay opción segura."
S12. "Fecha: JSON, EXIF/XMP, nombre, sistema. Incertidumbre: `date-unknown/`."
S13. "Escritura EXIF/XMP solo en copias, opcional."
S14. "Implementar la primera pantalla de Tauri 2 reutilizando el núcleo Rust: selección de carpetas por teclado, validación de acceso y espacio, y ejecución de plan sin escribir archivos."

## Tasks
- T1 | S1-S4 | inline | complete | Parser rejects `run` without `--copy` and validates required paths
- T2a | S2,S5,S7,S8 | inline | complete | `1385d71`: read-only media inventory, sidecar filenames, SHA-256, JSON stdout
- T2b.1 | S7 | inline | complete | `f8bbca5`: read capture timestamps from associated Takeout JSON; report missing or invalid values
- T2b.layout | S2,S9 | inline | complete | Read-only UTC paths; RED and GREEN in L11
- T2b.albums | S2,S9,S10 | inline | complete | Album and collision preview; RED and GREEN in L13
- T2b.copy | S3,S4,S5,S9 | inline | complete | Verified chronological copies without replacement; risk item 4; evidence in L15–L16.
- T2b.resume | S4,S5,S6 | inline | complete | SQLite-backed chronological resumption; risk items 4 and 5; evidence in L18–L19
- T2b.verify | S2,S5 | inline | complete | Read-only integrity check; risk item 2; evidence in L21–L22
- T2b.report | S4,S5 | inline | complete | Persist JSON without replacement; risk item 4; evidence in L24–L25.
- T2b.album-copy | S4,S5,S6,S10 | inline | complete | Verified album export with chronological default; risk item 3; evidence in L27–L28.
- T2b.2 | S5-S10 | inline | pending | Other date sources, manifest, copy, verification, output layouts
- T3 | S3–S6,S8–S11 | inline | complete | Combined export and album memberships; risk items 3, 4; evidence in L30–L31.
- T3.date | S2,S7,S12 | inline | complete | Read-only capture-date fallback preview; risk item 3; evidence in L33–L34.
- T3.export-date | S4–S6,S9,S11,S12 | inline | complete | Date fallbacks for new exports; prior destinations pinned; risk items 3, 4; evidence in L36–L37.
- T3.write-date | S3–S6,S8,S11,S13 | inline | complete | Optional capture-date metadata on staged JPEGs; risk items 1 and 4; evidence L39–L40.
- T4a | S2,S14 | inline | complete | Shared read-only desktop planning and directory checks; evidence L42.
- T4b | S14 | inline | blocked | Native keyboard folder selection, destination write-access and free-space checks, runtime proof; requires Tauri 2 build prerequisites.

## Log
L1. User request: implement the active Takeout Helper goal.
L2. Scope starts with the safe CLI core; GUI depends on a verified core.
L3. T1 verified: `cargo test` passes; plan accepts required paths; run refuses without `--copy` and does not change files. `cargo fmt` unavailable in installed Rust package.
L4. Current request: “Implementar plan real: escanear medios y sidecars JSON, calcular SHA-256, producir takeout-report.json sin modificar archivos, con tests de fixtures.”
L5. T2a (inline): scan an extracted Takeout folder, associate sibling JSON names, report SHA-256 and duplicates to stdout; the CLI itself creates no report file. T2b: metadata values, safe copy, SQLite, verification and layout remain pending. Pre-existing T2 draft fails to compile with E0382. Prior T1 RED was not observed.
L6. T2a: fixture failed against the text-only CLI, then passed against JSON stdout. `cargo test --locked --offline`: four passing tests (three unit, one CLI). `cargo fmt -- --check`: unavailable. Review mode off. Independent verification pending for the dependency changes. Engram mirror pending if project is not registered in the memory store.
L7. Independent disposable-copy verification passed: SHA-256 values, both sidecar naming patterns, duplicate attribution, unchanged inputs and run refusal with exit 2. CLI refusal probe added; locked offline suite: five tests passed.
L8. T2a committed as `1385d71`; no push. Next bounded unit: parse Google Takeout `photoTakenTime.timestamp` in associated sidecars and surface invalid/missing dates without guessing.
L9. T2b.1: fixture failed before capture fields existed, then passed with exact Unix seconds and distinct missing/invalid sidecar states; full locked offline suite: five tests passed. No dependency or parser changes. `cargo fmt` unavailable. Next: resolve dates and produce destination paths without writing files.
L10. “Añadir al JSON de `plan` las rutas cronológicas propuestas (`YYYY/MM/` o `date-unknown/`) y probar con fixtures que no se crean archivos ni se modifica el origen.” Preview uses existing Takeout capture timestamps in UTC; fallback sources, album layout and filename collision resolution remain separate.
L11. RED: CLI fixture expected the first proposed path but received null. GREEN: expected chronological and date-unknown paths, unchanged input bytes and absent output. Locked offline suite: five tests passed. Separate UTC probe under Pacific/Honolulu: six dates passed, including pre-epoch, leap day and both supported year bounds. No dependencies or CLI parser changes.
L12. “Añadir al JSON de plan la vista previa por álbumes y la resolución determinista de colisiones con un hash corto; probar con fixtures que ni el origen ni el destino cambian.” Preview both layouts without adding CLI flags. Infer album names from first-level folders under Google Photos (or the selected photos root); omit year buckets and loose files.
L13. RED: CLI fixture received no album preview. GREEN: album folder inferred, annual bucket omitted, both layouts resolve colliding planned paths with stable short hash and counter. Repeated reports identical; source and existing destination bytes unchanged. Locked offline suite: six tests passed. No dependencies or CLI parser changes; rustfmt unavailable.
L14. “Implementar una primera copia cronológica con `run --copy`, sin sobrescribir destinos existentes, y probar que verifica el SHA-256 de la copia y conserva intacto el origen.” SQLite and resume are out of this slice.
L15. T2b.copy RED: command refused as not implemented. GREEN: verified chronological copy, no replacement, source bytes preserved, forced SHA-256 mismatch prevents publication and removes staging file. Locked offline suite: eight tests passed. Baseline plan/verify output and exit unchanged. Independent atomic-publication verification pending. No new dependencies; rustfmt unavailable.
L16. Independent probe confirmed competing processes publish exactly one copy, keep source bytes unchanged, and leave no staging files on rejection. Restored baseline help text after the compatibility finding; stdout, stderr and exit code match ec3f6b9 for `--help`, `run --help` and `run` without `--copy`. Added concurrent-publication and Unix nested-destination-symlink CLI regressions. Locked offline suite: 10 passed. No real backup touched.
L17. “Registrar cada copia verificada en un manifiesto SQLite y probar con archivos sintéticos que una ejecución interrumpida puede reanudarse sin sobrescribir ni repetir copias válidas.” Reinvoke the same command; preserve no-replace semantics and reject changed or unrelated destination files.
L18. Locked offline suite: 11 passed on Cargo 1.75, including conflict interruption, SQLite verification state, simulated publish/commit gap and reuse without recopy. Compared plan, verify and help stdout/stderr/exit to a1c811d. Independent verification pending; rustfmt unavailable. Bundled SQLite; ahash lock pinned to 0.8.11 to avoid a transitive crate incompatible with Cargo 1.75.
L19. Independent scratch verification reported no blockers for T2b.resume; parent reran the locked offline suite (11 passed). Covered a conflict and simulated publish/commit interruption, not a physical power loss or disk-full run. Next unit: read-only verify against the SQLite manifest.
L20. “Implementar `verify --output Fotos` en modo de solo lectura: comparar el SHA-256 de cada copia con el manifiesto SQLite y probar que informa archivos faltantes o alterados sin modificar la biblioteca ni el manifiesto.”
L21. RED: verify returned the old unavailable response. GREEN: 12 locked offline tests passed; the new CLI fixture checks clean, missing, changed and escaping manifest paths, with no change to file bytes or manifest bytes/mtime. No dependency changes. RDD off; independent containment check pending.
L22. Independent verification found no blockers for T2b.verify, including manifest path confinement and the read-only SQLite connection. Parent reran the locked offline suite: 12 passed. Next unit: persist a copy-run JSON report without replacing unrelated files.
L23. “Guardar takeout-report.json al finalizar run --copy y probar con archivos sintéticos que el reporte es válido y que no se sobrescribe un archivo existente.” Use numbered reports when the base name is occupied so successful resumptions retain their own reports.
L24. RED: report file missing. GREEN: 13 locked offline tests passed, including persisted bytes identical to stdout, first report and unrelated numbered file unchanged, successful reuse with a fresh numbered report. No dependencies or parser changed; rustfmt unavailable. Independent concurrent-publication verification pending.
L25. Independent review confirmed report persistence and no-replace semantics. Parent probe confirmed two successful concurrent same-input runs publish two complete reports matching stdout; a pre-existing report symlink and its target were preserved, sources unchanged, no staging artifacts remained, and a failed run did not publish a report. Parent locked offline suite: 13 passed. Next unit: select and execute album layout.
L26. “Añadir a run --copy un modo de salida por álbumes que reutilice las rutas del plan y verificar con archivos sintéticos la estructura Albums/<nombre>/, la reanudación y la preservación de originales y destinos existentes.” Album-only mode skips unassigned media and reports the count; both layouts remain a separate unit.
L27. RED: the album CLI fixture failed because --layout was not recognized. GREEN: 15 locked offline tests passed, including album conflict, resumed copy, verify, and parser isolation. Differential stdout/stderr/exit check matched baseline df024bb for plan, verify and run refusal after excluding the intentional usage addition. Independent compatibility verification pending.
L28. Discarded the first verifier result after workspace interference; intended source diff was retained and no stash remained. Independent verification on a fresh isolated snapshot passed all 15 locked offline tests and probes for album paths, SQLite and JSON hashes, conflict/restart and parser isolation. Parent confirmed the snapshot matched the pending diff and reran the focused conflict/restart fixture. RDD off; rustfmt unavailable. Combined layout remains pending.
L29. “Implementar la salida combinada con una copia cronológica y referencias seguras por álbum. Probar con archivos sintéticos que SQLite conserva varias pertenencias por foto y que la reanudación no duplica ni sobrescribe archivos.” Combined mode groups identical bytes by SHA-256, prefers a dated representative, and links album paths to the verified chronological copy, never to the source. Add membership schema only in combined mode.
L30. RED: combined CLI fixture failed because `both` was rejected. GREEN: 16 locked offline tests passed in the isolated candidate. Fixture checks a dated chronological copy, two same-inode album paths, two SQLite memberships, original bytes, conflict preservation, the simulated link/commit gap, and a repeat run with no new media entries. Baseline 6c70235 matched stdout/stderr/exit for eight prior CLI invocations after normalizing the intentional help addition. Rustfmt unavailable; independent verification pending.
L31. Independent isolated verification returned no blockers and confirmed baseline compatibility. Parent confirmed all six changed files matched the isolated candidate before log closure and reran the combined conflict/restart fixture (1 passed). RDD off. Next unit: date fallback.
L32. “Implementar la prioridad JSON → EXIF/XMP → nombre → sistema en plan y probar con fixtures la precedencia, date-unknown y que no se escriban archivos.” Apply only to plan; existing run/resume path policy stays unchanged until library paths can be pinned safely. No new dependencies.
L33. RED: malformed JSON fixture received invalid_sidecar rather than exif. GREEN: 17 locked offline tests passed. Fixture proved source precedence, UTC offset conversion, invalid-date fallback, date-unknown, unchanged inputs and absent output. Six prior help/run/verify invocations matched baseline 63c1212 stdout/stderr/exit. No dependencies; rustfmt unavailable; independent verification pending.
L34. Independent verification reported no blockers for S2, S7 and S12. Parent matched all six candidate files to the isolated snapshot and reran the date precedence fixture (1 passed). RDD off. Export destinations unchanged.
L35. “Hacer que `run --copy` use la misma prioridad de fechas que `plan` para nuevas copias, conservando las rutas ya registradas en SQLite. Probar que una biblioteca existente se reanuda sin duplicar ni sobrescribir archivos.”
L36. RED: new filename-dated export was missing at the expected chronological path. GREEN: 18 locked offline tests passed. Parent separately created chronological and combined libraries with baseline caad731 and resumed with the candidate; reused registered paths, copied one new dated entry, kept old inode, hash and mtime, and verified the library. Existing plan/verify stdout, stderr and exit unchanged. Independent check pending; rustfmt unavailable.
L37. Independent verification found no blockers for T3.export-date. Parent confirmed all seven files matched the isolated candidate and reran the new CLI fixture (1 passed). RDD off. Actual cancellation, power loss, disk full and other operating systems were not exercised.
L38. “Implementar la escritura opcional de la fecha de captura en EXIF/XMP sobre copias JPEG temporales, sin reemplazar metadatos existentes. Probar con fixtures que los originales quedan intactos y que `verify` comprueba el SHA-256 de las copias publicadas.”
L39. RED: option unavailable on baseline. GREEN: 19 locked offline tests passed; all layouts, plain copy retained, original files and sidecars unchanged, published SHA-256 verified, tampering rejected, and missing edited copy reproduced after sidecar changed. Baseline differential: plan, default copy/resume, verify outputs identical; v1 verify did not change database bytes. Independent verification pending.
L40. Independent suite passed: 19 candidate, 18 baseline; no blockers reported. Parent matched all nine candidate files, reran the focused CLI fixture, parsed EXIF and XMP independently, compared both manifest hashes to actual bytes, and recovered from a simulated publish/commit gap after changing the source sidecar. RDD off; rustfmt unavailable. Real cancellation, power loss, disk full and other operating systems untested.
L41. “Implementar la primera pantalla de Tauri 2 reutilizando el núcleo Rust: selección de carpetas por teclado, validación de acceso y espacio, y ejecución de plan sin escribir archivos.” Linux has Rust 1.75, no cached Tauri 2, and no WebKitGTK 4.1/GTK 3 development packages. Continue with the reusable read-only core; defer the native integration and filesystem capacity probe.
L42. RED: desktop fixture could not import a shared crate. GREEN: desktop folder fixture and all 19 prior checks passed offline. CLI differential matched stdout, stderr and exit for help, plan, run refusal, copy and verify vs ad4ad2a. No Tauri build, free-space or destination write-access proof; native work blocked by prerequisites.
