# lil-code-sandbox

Sets the filesystem and network restrictions for child processes on macOS and Linux. The restrictions also apply to tools those processes launch.

The [agents](../agents/) crate uses these restrictions when it launches a provider.

[Source](src/lib.rs) · [Tests](tests/)
