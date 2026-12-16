"""Check the independent JSON Schema binding against shared conformance vectors."""
import json
from pathlib import Path
from jsonschema import Draft202012Validator

root = Path(__file__).resolve().parents[1]
schema = json.loads((root / "spec/contracts/mandates.schema.json").read_text())
Draft202012Validator.check_schema(schema)
vectors = json.loads((root / "crates/agent-mandates/tests/fixtures/wire.json").read_text())
legacy = root / "crates/agent-mandates/tests/fixtures/legacy_registry.json"
for entry in json.loads(legacy.read_text())["commands"]:
    vectors.append(dict(kind="Command", valid=True, input=entry["command"]))
for case in vectors:
    target = {"$defs": schema["$defs"], "$ref": "#/$defs/" + case["kind"]}
    if Draft202012Validator(target).is_valid(case["input"]) != case["valid"]:
        raise ValueError(case)
print(f"Validated the schema and {len(vectors)} examples")
