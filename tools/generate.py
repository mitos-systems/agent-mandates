"""Compile the v1 contract to Rust, JSON Schema and a protocol reference."""
import argparse
import json
from pathlib import Path
import re
import subprocess

ROOT = Path(__file__).resolve().parents[1]
SPEC = ROOT / "spec/contracts"
CHECK = argparse.ArgumentParser()
CHECK.add_argument("--check", action="store_true")
check = CHECK.parse_args().check


def unique(pairs):
    result = dict(pairs)
    if len(pairs) != len(result):
        raise ValueError("duplicate contract key")
    return result


def load(name):
    return json.loads((SPEC / f"{name}.json").read_text(), object_pairs_hook=unique)


def write(path, data):
    if check:
        if not path.exists() or path.read_text() != data:
            raise SystemExit(f"stale generated file {path.relative_to(ROOT)}")
    else:
        path.write_text(data)


def schema(t):
    if isinstance(t, dict):
        return {"type": "object", "additionalProperties": False,
                "required": [k for k, v in t.items() if not v.startswith("Option<")],
                "properties": {k: schema(v) for k, v in t.items()}}
    if t in ("String", "bool"):
        return {"type": "string" if t == "String" else "boolean"}
    if t in ("usize", "u16", "u32", "u64", "i64"):
        bits = 64 if t == "usize" else int(t[1:])
        bound = 2 ** (bits - int(t.startswith("i")))
        return {"type": "integer", "minimum": -bound if t.startswith("i") else 0,
                "maximum": bound - 1}
    if "<" not in t:
        if t not in names:
            raise ValueError(f"unknown type {t}")
        return {"$ref": "#/$defs/" + t}
    kind, inner = t.removesuffix(">").split("<", 1)
    if kind == "Box":
        return schema(inner)
    if kind == "Option":
        return {"anyOf": [schema(inner), {"type": "null"}]}
    if kind == "BTreeMap":
        key, value = inner.split(", ", 1)
        return {"type": "object", "propertyNames": schema(key),
                "additionalProperties": schema(value)}
    if kind in ("Vec", "BTreeSet"):
        return {"type": "array", "items": schema(inner), "uniqueItems": kind == "BTreeSet"}
    raise ValueError(t)


def rust_fields(fields, visibility, defaults=(), field_docs=None, omit_none=()):
    for name in omit_none:
        if not fields.get(name, "").startswith("Option<"):
            raise ValueError(f"omit_none requires an optional field: {name}")
    field_docs = field_docs or {}
    if unknown := field_docs.keys() - fields.keys():
        raise ValueError(f"unknown documented fields {unknown}")

    def field(k, t):
        attr = "#[serde(default)]" if k in defaults else ""
        if k in omit_none:
            attr += '#[serde(skip_serializing_if = "Option::is_none")]'
        if t.startswith("BTreeSet<"):
            attr += '#[serde(deserialize_with = "crate::unique_set")]'
        doc = f"#[doc = {json.dumps(field_docs[k], ensure_ascii=False)}]" if k in field_docs else ""
        return f"{doc}{attr}{visibility}{k}: {t}"
    return ",".join(field(k, t) for k, t in fields.items())


def definition(name, item):
    derives = ["Clone", "Debug", "PartialEq", "Eq", "Serialize", "Deserialize"]
    if item.get("ordered"):
        derives.extend(["PartialOrd", "Ord"])
    if item.get("copy"):
        derives.append("Copy")
    rust.append("/// " + item["doc"])
    rust.append("#[derive(" + ", ".join(derives) + ")]")
    rust.append("#[serde(deny_unknown_fields)]")
    if "fields" in item:
        fields = rust_fields(item["fields"], "pub ", item.get("defaults", ()), item.get("field_docs"), item.get("omit_none", ()))
        rust.append("pub struct " + name + "{" + fields + "}")
        result = schema(item["fields"])
        for field in item.get("defaults", ()):
            result["required"].remove(field)
        return result
    if item.get("snake_case"):
        rust.append('#[serde(rename_all = "snake_case")]')
    if "values" in item:
        values = item["values"]
        rust.append("pub enum " + name + "{" + ",".join(values) + "}")
        if item.get("snake_case"):
            values = [re.sub("([A-Z])", r"_\1", v).lower().lstrip("_") for v in values]
        return {"type": "string", "enum": values}
    choices = []
    rust.append("pub enum " + name + "{")
    for tag, payload in item["variants"].items():
        if payload is None:
            rust.append(tag + ",")
            choices.append({"const": tag})
        else:
            suffix = ("{" + rust_fields(payload, "") + "}" if isinstance(payload, dict)
                      else "(" + payload + ")")
            rust.append(tag + suffix + ",")
            choices.append({"type": "object", "required": [tag], "additionalProperties": False,
                            "properties": {tag: schema(payload)}})
    rust.append("}")
    return {"oneOf": choices}


types = load("types")
commands = load("commands")
items = unique([(k, v) for group in ("registries", "objects", "records", "commands")
                for k, v in load(group).items()])
names = set(items) | set(types["identifiers"]) | {"Version", "Error"}
rust = ["// Generated by tools/generate.py. Edit spec/contracts instead.",
        "use serde::{Serialize, Deserialize};", "use std::collections::{BTreeMap, BTreeSet};",
        f'pub const CONTRACT_VERSION: u32 = {types["version"]};']
docs = ["# Agent Mandates v" + str(types["version"]), "",
        "Generated from the contract files by `tools/generate.py`.", "", "## Requests", ""]
defs = {}
for name in types["identifiers"] + ["Version"]:
    rust.append("/// " + types["docs"][name])
    scalar = "u64" if name == "Version" else "String"
    defs[name] = schema(scalar)
    copy = "Copy," if scalar == "u64" else ""
    rust.append(f"#[derive({copy}Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]"
                f"#[serde(transparent)] pub struct {name}(pub {scalar});")
    if scalar == "String":
        rust.append(f"impl From<&str> for {name} {{fn from(s: &str) -> Self {{Self(s.into())}}}}")
rust.append("/// Stable refusal codes for v1 clients. Host diagnostics can carry additional detail.")
defs["Error"] = {"enum": list(types["errors"])}
rust.append("#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error, Serialize, Deserialize)] pub enum Error {")
for name, message in types["errors"].items():
    rust.append(f'#[error({json.dumps(message)})] {name},')
rust.append("}")
for name, item in items.items():
    defs[name] = definition(name, item)
    if name in commands:
        docs.append(f'- **{name}** — {item["doc"]} ' + ", ".join(
            f"`{key}`" for key in item.get("variants", item.get("fields", {}))))

rust.append("/// Select a request type from a trusted endpoint before decoding JSON.")
rust.append("#[derive(Clone,Copy,Debug,PartialEq,Eq)] pub enum RequestKind {" + ",".join(commands) + "}")
rust.append("impl RequestKind {pub const ALL: &[Self] = &[" +
            ",".join("Self::" + name for name in commands) + "];")
rust.append("pub fn validate(self, bytes:&[u8], max_bytes:usize) -> Result<(), Error> {match self {")
for name in commands:
    rust.append(f"Self::{name} => crate::decode::<{name}>(bytes,max_bytes).map(|_|()),")
rust.append("}}}")
docs.extend(["", "## Refusals", ""])
for name, message in types["errors"].items():
    docs.append(f"- **{name}** — {message}")

for state, machine in load("machines").items():
    events, rows = machine["events"], machine["rows"]
    if set(rows) != set(items[state]["values"]) or len(set(events)) != len(events):
        raise ValueError(f"invalid state or event vocabulary for {state}")
    arg = state if state == "Lifecycle" else state.removesuffix("State") + "Event"
    if arg != state:
        rust.append(f"/// Events accepted by the [{state}] transition table.")
        rust.append("#[derive(Clone,Copy,Debug,PartialEq,Eq)] pub enum " + arg + "{" + ",".join(events) + "}")
    elif events != items[state]["values"]:
        raise ValueError("lifecycle events must name target states")
    docs.extend(["", "## " + state, "", "A dash means rejection. Transitions also require the applicable guards.", "",
                 "| State | " + " | ".join(events) + " |", "| --- " * (len(events) + 1) + "|"])
    rust.append(f"impl {state} {{pub fn step(&self, event: {arg}) -> Result<Self,Error> {{match (self,event) {{")
    for start, cells in rows.items():
        docs.append("| " + start + " | " + " | ".join(c or "—" for c in cells) + " |")
        for event, dest in zip(events, cells, strict=True):
            if dest is not None and dest not in rows:
                raise ValueError(f"unknown target {dest}")
            result = f"Ok(Self::{dest})" if dest else "Err(Error::Invalid)"
            rust.append(f"(Self::{start}, {arg}::{event}) => {result},")
    rust.append("}}}")

formatted = subprocess.run(["rustfmt", "--edition", "2024", "--emit", "stdout"],
                           input="\n".join(rust), text=True, capture_output=True, check=True)
write(ROOT / "crates/mandates-contract/src/generated.rs", formatted.stdout)
write(SPEC / "reference.md", "\n".join(docs) + "\n")
write(SPEC / "mandates.schema.json", json.dumps({
    "$schema": "https://json-schema.org/draft/2020-12/schema",
    "title": "Agent Mandates v1 requests",
    "anyOf": [schema(name) for name in commands], "$defs": defs
}, indent=2) + "\n")
