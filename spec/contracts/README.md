# Contract v1

The JSON files below are the normative inputs. Field order is significant for the existing Serde journal projection. Preserve all identifiers, enum spellings, existing fields and integer widths when making compatible changes.

| Source | Meaning |
| --- | --- |
| [types](types.json) | Contract version, opaque string IDs and stable error names |
| [registries](registries.json) | Closed vocabularies and their wire casing |
| [objects](objects.json) | Mandates, limits, terms, projections and supporting objects |
| [commands](commands.json) | Request shapes and tagged operations |
| [records](records.json) | Versioned domain records and registry journal events |
| [machines](machines.json) | Total transition tables for representative lifecycle, session state and effect state |

Each definition includes a `doc` summary for generated Rust documentation. Use `field_docs` to explain individual fields by name. These annotations do not change wire shapes.

Each object has `fields`, `values` or `variants`. A field names a scalar, another definition or a container. The container notation describes JSON as follows.

| Notation | JSON |
| --- | --- |
| `Vec<T>` | Ordered array |
| `BTreeSet<T>` | Array of unique elements, serialized in Rust ordering |
| `BTreeMap<K, V>` | Object keyed by strings, serialized in Rust key order |
| `Option<T>` | Value, null or omitted field |
| `Box<T>` | Same wire value as T |

An optional field listed in `omit_none` is omitted when absent. This keeps ordinary v1 journal events byte-compatible when adding optional investigation funding metadata.

An externally tagged command has one member named for the variant. Unit variants are strings. A variant with fields has a closed object payload. Only fields listed under `defaults` or typed as optional may be omitted. IDs are references. Version numbers and economic quantities are integers. Use an exact JSON reader for the entire u64 range. Counts typed as `usize` must additionally fit the host.

Use the named definition in `$defs` for a particular operation. The schema root accepts the union of request shapes. A host selects the appropriate type from its endpoint. Use `decode::<T>(bytes, max_bytes)` or `RequestKind::validate` on the original bytes for duplicate member detection, integer syntax and the byte limit. Direct Serde deserialization of backups is reserved for trusted storage. Hosts enforce the input limit before buffering. Decoding a host-only request conveys no authority.

For each machine, row keys name states and columns follow the ordered event list. A null cell rejects the move. For the representative lifecycle the event is the requested target. The session agreement event follows validation of every acceptance. Additional checks such as expiry, scope and available funding run in the rules. Other checks including case semantics and investigation advancement are handwritten.

Edit the inputs, then run `python3 tools/generate.py` and review the generated changes. Run the checks in the root README. Incompatible changes require a new contract version, a migration strategy and fixtures for existing journals.
