# LilCodeSDK

This Swift package builds separately from the Mac apps. Apple Swift OpenAPI
Generator creates the internal client and wire types at build time. The public
`LilCodeAPI` takes a URL and a caller-supplied transport. The package supplies
no network transport, credentials, discovery process or background service.
Neither Lil Code nor Pixelbook imports it.

## Test the checked-in snapshot

Run `swift test --force-resolved-versions` here. Once SwiftPM has downloaded
the pinned dependencies, generation uses only the checked-in files. The tests
use a recording transport with synthetic JSON for every POST and an in-memory
event stream for `GET /v1/events`.

## Check a new export

Use a trusted offline export of the server registry. These commands assume
`lil-code` is already on your path. The check itself needs only the resulting
file, Python 3.9 or later and Swift.

```sh
mkdir -p .build
lil-code api openapi > .build/api.json
Scripts/check .build/api.json
```

The check compares the Swift projection, schema fingerprint and typed test
cases, then runs the suite with the export’s actual request examples in memory.
To adopt an intentional change, review the server contract first, run
`python3 Scripts/project.py .build/api.json --write`, review the two generated
files and run the check again. When methods change, update the expected count
in `OperationTests`. Keep raw exports and generated Swift client code out of Git.

## Swift adaptations

[project.py](Scripts/project.py) walks the request and response references
separately. It keeps closed inputs strict and opens response objects and
string enums to additions. Object discriminators still select a single known
shape. Optional references can decode null as nil. The
[generator configuration](Sources/LilCodeSDK/openapi-generator-config.yaml)
maps unsigned aliases to Swift integers of the declared widths. These changes
apply only to the generated Swift client. The server export remains authoritative.
