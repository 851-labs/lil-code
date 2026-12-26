"""Build or check the Swift generator's input from an offline registry export."""

import argparse
import hashlib
import json
import re
from copy import deepcopy
from pathlib import Path

PACKAGE = Path(__file__).resolve().parents[1]
TARGET = PACKAGE / "Sources" / "MisoSDK" / "openapi.json"
CASES = PACKAGE / "Tests" / "MisoSDKTests" / "OperationCases.swift"
UNSIGNED = {"uint", "uint8", "uint16", "uint32", "uint64"}


def referenced_schemas(root, source):
    """Classify by use, since even a response name can contain 'Input'."""
    names = set()

    def visit(item):
        if isinstance(item, list):
            for value in item:
                visit(value)
        elif isinstance(item, dict):
            ref = item.get("$ref", "")
            if ref.startswith("#/components/schemas/"):
                name = ref.split("/")[-1]
                if name not in names:
                    names.add(name)
                    visit(source[name])
            for child in item.values():
                visit(child)

    visit(root)
    return names


def project(document):
    document = deepcopy(document)
    if not document["openapi"].startswith("3.1.") or document["info"]["version"] != "1":
        raise ValueError("Expected a Miso HTTP v1 OpenAPI 3.1 export")
    auth = document["components"]["securitySchemes"].get("BearerAuth")
    if document["security"] != [{"BearerAuth": []}] or auth != {"type": "http", "scheme": "bearer"}:
        raise ValueError("The authentication contract changed")

    path_items = document["paths"]
    if path_items["/v1/events"]["get"]["operationId"] != "events":
        raise ValueError("Missing events operation")
    seen = set()
    for route, methods in path_items.items():
        if route == "/v1/events":
            continue
        parts = route.removeprefix("/v1/").split(".")
        expected = parts[0] + "".join(p[:1].upper() + p[1:] for p in parts[1:])
        operation = methods["post"]
        if (operation["operationId"] != expected or expected in seen
                or not re.fullmatch(r"/v1/[a-z][a-zA-Z0-9]*(?:\.[a-z][a-zA-Z0-9]*)*", route)):
            raise ValueError(f"Unexpected or duplicate operation for {route}")
        seen.add(expected)
        # Fixtures are supplied to the in-memory tests, never to the library.
        operation["requestBody"]["content"]["application/json"].pop("example", None)

    components = document["components"]
    source = components["schemas"]
    schemas = {}
    widths = set()

    def adapt(schema, reading, optional=False):
        if schema is True:
            return {}
        if not isinstance(schema, dict):
            raise ValueError(f"Unsupported schema {schema!r}")
        node = {k: v for k, v in schema.items() if k not in ("description", "title", "examples")}
        if "anyOf" in node:
            choices = node.pop("anyOf")
            if not (optional and len(choices) == 2 and "$ref" in choices[0]
                    and choices[1] == {"type": "null"}):
                raise ValueError("Review a new union before generating optional fields")
            # Only an optional reference can collapse null to nil in generated
            # models. Mutation retries use the original body, never re-encoding.
            node.update(choices[0])

        if "oneOf" in node:
            choices = node["oneOf"]
            if all(v.get("type") == "string" for v in choices):
                values = [item for v in choices for item in (v["enum"] if "enum" in v else [v["const"]])]
                return {"type": "string"} if reading else {"type": "string", "enum": values}
            node["oneOf"] = [adapt(v, reading) for v in choices]

        if reading:
            node.pop("enum", None)
            if node.get("additionalProperties") is False:
                del node["additionalProperties"]
        # A discriminant must still select exactly one concrete object shape.
        if "const" in node:
            node["enum"] = [node.pop("const")]
        if "properties" in node:
            required = set(node.get("required", []))
            node["properties"] = {
                name: adapt(field, reading, name not in required)
                for name, field in node["properties"].items()
            }
        if "items" in node:
            node["items"] = adapt(node["items"], reading)
        if isinstance(node.get("additionalProperties"), dict):
            node["additionalProperties"] = adapt(node["additionalProperties"], reading)
        fmt = node.get("format", "")
        if fmt.startswith("uint"):
            if fmt not in UNSIGNED or node.get("type") not in ("integer", ["integer", "null"]):
                raise ValueError(f"Unexpected unsigned field {node}")
            if isinstance(node["type"], list) and not optional:
                raise ValueError("A required nullable number needs explicit presence handling")
            widths.add(fmt)
            return {"$ref": "#/components/schemas/Unsigned" + fmt[4:]}
        return node

    inputs = referenced_schemas([v["post"]["requestBody"] for v in path_items.values() if "post" in v], source)
    outputs = referenced_schemas([components["responses"]] + [
        op["responses"] for methods in path_items.values() for op in methods.values()
    ], source)
    if inputs & outputs or set(source) != inputs | outputs:
        raise ValueError("Review shared or unclassified request and response schemas")
    for name, schema in source.items():
        schemas[name] = adapt(schema, name in outputs)
    for fmt in widths:
        name = "Unsigned" + fmt[4:]
        if name in schemas:
            raise ValueError(f"Swift alias collides with {name}")
        schemas[name] = {"type": "integer", "format": fmt, "minimum": 0}

    # Workspace snapshots and events embed the same records as the individual
    # reads. Share their generated types and validation, checking the entire
    # nested shape before substituting references.
    def share(ref, target):
        old, new = schemas[ref], schemas[target]
        if old == {"$ref": "#/components/schemas/" + target}:
            return
        def compare(a, b):
            if a == b:
                return
            if isinstance(a, dict) and isinstance(b, dict) and a.keys() == b.keys():
                if "$ref" in a:
                    share(a["$ref"].split("/")[-1], b["$ref"].split("/")[-1])
                else:
                    for key in a:
                        compare(a[key], b[key])
            elif isinstance(a, list) and isinstance(b, list) and len(a) == len(b):
                for x, y in zip(a, b):
                    compare(x, y)
            else:
                raise ValueError(f"Review differing shapes for {ref} and {target}")
        compare(old, new)
        schemas[ref] = {"$ref": "#/components/schemas/" + target}

    share("ThreadListResultThread", "ThreadReadResultThread")
    for prefix in ("ChangeEvent", "WorkspaceReadResult"):
        share(prefix + "Thread", "ThreadReadResultThread")
        share(prefix + "Sidebar", "SidebarReadResult")
        share(prefix + "Account", "AccountListResultAccount")
        share(prefix + "ProjectView", "ProjectListResultProjectView")
    share("WorkspaceReadResultAgent", "AgentListResultAgent")
    for suffix in ("Approval", "Question", "Turn", "Entry"):
        share("ChangeEvent" + suffix, "ThreadReadResult" + suffix)

    # Swift generates a closed enum for oneOf and drops sibling properties.
    # Decode the shared identity and the tagged payload from the same object.
    change = schemas["ChangeEvent"]
    for variant in change["oneOf"]:
        variant["properties"].update(change["properties"])
        variant["required"].extend(change["required"])
    schemas["ChangeEvent"] = {"oneOf": change["oneOf"]}
    entry = schemas["ThreadReadResultEntry"]
    schemas["ThreadReadResultEntryContent"] = {"oneOf": entry.pop("oneOf")}
    schemas["ThreadReadResultEntryHeader"] = entry
    schemas["ThreadReadResultEntry"] = {"allOf": [
        {"$ref": "#/components/schemas/ThreadReadResultEntryHeader"},
        {"$ref": "#/components/schemas/ThreadReadResultEntryContent"},
    ]}
    # The generator tries variants in order. Only the last accepts a future tag.
    for name, tag in [("ThreadReadResultEntryContent", "kind"), ("ThreadReadResultToolCall", "type")]:
        schemas[name]["oneOf"].append({
            "type": "object", "required": [tag], "properties": {tag: {"type": "string"}},
        })

    components["schemas"] = schemas
    return document


def render(value, depth=0):
    """One line per operation and schema keeps generated diffs local."""
    if not isinstance(value, dict) or depth >= 3:
        return json.dumps(value, ensure_ascii=False, sort_keys=True, separators=(",", ":"))
    indent = "  " * depth
    lines = [f'{indent}  {json.dumps(k)}: {render(v, depth + 1)}' for k, v in sorted(value.items())]
    return "{\n" + ",\n".join(lines) + "\n" + indent + "}"


def example(schema, source):
    """Synthetic minimum shape. The optional export check supplies real examples."""
    if "$ref" in schema:
        return example(source[schema["$ref"].split("/")[-1]], source)
    for union in ("oneOf", "anyOf"):
        if union in schema:
            return example(schema[union][0], source)
    if "const" in schema:
        return schema["const"]
    if "enum" in schema:
        return schema["enum"][0]
    kind = schema.get("type", "object")
    if isinstance(kind, list):
        kind = next(k for k in kind if k != "null")
    if kind == "object":
        return {k: example(schema["properties"][k], source) for k in schema.get("required", [])}
    if kind in ("number", "integer"):
        return max(1, schema.get("minimum", 0))
    return {"string": "example", "array": [], "boolean": True}[kind]


def operation_cases(document):
    source = document["components"]["schemas"]

    def literal(value):
        body = json.dumps(value, sort_keys=True, separators=(",", ":"))
        if '"#' in body or "\\#" in body:
            raise ValueError("Review raw Swift fixture escaping")
        return '#"' + body + '"#'

    # Catch changes that the Swift view intentionally erases, such as adding
    # a case to an open response enum. Examples remain outside the package.
    shape = json.dumps(source, sort_keys=True, separators=(",", ":")).encode()
    lines = [
        "// Generated by Scripts/project.py from schema shapes. Contains no request examples.",
        f"// Source schemas SHA-256 {hashlib.sha256(shape).hexdigest()}",
        "@testable import MisoSDK",
        "",
        "extension OperationCase {",
        "    typealias S = Components.Schemas",
        "    static let all: [OperationCase] = [",
    ]
    for route, methods in sorted(document["paths"].items()):
        if "post" not in methods:
            continue
        operation = methods["post"]
        name = operation["operationId"]
        prefix = name[:1].upper() + name[1:]
        request = operation["requestBody"]["content"]["application/json"]["schema"]
        response = operation["responses"]["200"]["content"]["application/json"]["schema"]
        lines.extend([
            f'        .init("{route}", "{name}", S.{prefix}Input.self,',
            f'            {literal(example(request, source))}, {literal(example(response, source))}',
            '        ) {',
            f'            try await $0.{name}(body: .json($1)).ok.body.json',
            '        },',
        ])
    # A minimal example omits nullable fields. Exercise every populated
    # optional reference too, so a skipped property cannot pass silently.
    lines.extend(["    ]", "", "    static func checkReferences() throws {"])
    for name, schema in sorted(source.items()):
        for key, field in sorted(schema.get("properties", {}).items()):
            if "anyOf" not in field:
                continue
            if not re.fullmatch("[A-Za-z][A-Za-z0-9]*", name):
                raise ValueError("Review Swift reference type name")
            value = example(schema, source)
            value[key] = example(field, source)
            lines.append(f"        try roundTrip(S.{name}.self, {literal(value)})")
    return "\n".join(lines + ["    }", "}", ""])


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("document", type=Path, help="JSON written by miso api openapi")
    parser.add_argument("--write", action="store_true", help="refresh the Swift projection")
    args = parser.parse_args()
    document = json.loads(args.document.read_bytes())
    outputs = {TARGET: render(project(document)) + "\n", CASES: operation_cases(document)}
    for path, output in outputs.items():
        if args.write:
            path.write_text(output, encoding="utf-8")
        elif output != path.read_text(encoding="utf-8"):
            raise SystemExit(f"{path.name} differs. Review the export and use --write to refresh it.")
    action = "Wrote" if args.write else "Matched"
    print(f"{action} {len(document['paths']) - 1} POST methods and GET /v1/events")


if __name__ == "__main__":
    main()
