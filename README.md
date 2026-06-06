# ecs-task-env-extractor

A small CLI that extracts environment variables from an ECS task definition and
writes them to a `.env` file. The task definition can be read from a local JSON
file or fetched live from AWS.

## Installation

```sh
cargo build --release
# binary: ./target/release/ecs-task-env-extractor
```

Or run directly during development with `cargo run -- <args>`.

## Usage

```
ecs-task-env-extractor (--file <PATH> | --task-def <FAMILY|FAMILY:REV|ARN>)
                       [--container <NAME>]
                       [--output <PATH>]
                       [--region <REGION>]
                       [--force]
```

You must provide exactly one input source: `--file` or `--task-def`.

### Options

| Flag | Description |
| --- | --- |
| `--file <PATH>` | Read a local task definition JSON file. Accepts both the raw shape and the `aws ecs describe-task-definition` output (`{"taskDefinition": {...}}`). |
| `--task-def <REF>` | Fetch the task definition from AWS by family, `family:revision`, or full ARN. Uses the standard AWS credential/config chain. |
| `--container <NAME>` | Container to extract from. Defaults to the first container in the definition. |
| `-o`, `--output <PATH>` | Output path. Defaults to `.env`. Use `-` to write to stdout. |
| `--region <REGION>` | AWS region (only used with `--task-def`). Falls back to the default config chain. |
| `--force` | Overwrite the output file if it already exists. |

## Examples

Extract from a local file into `.env`:

```sh
ecs-task-env-extractor --file taskdef.json
```

Pick a specific container and print to stdout:

```sh
ecs-task-env-extractor --file taskdef.json --container sidecar --output -
```

Fetch the latest revision of a task definition from AWS:

```sh
ecs-task-env-extractor --task-def my-app --region us-east-1
```

Pipe directly from the AWS CLI:

```sh
aws ecs describe-task-definition --task-definition my-app > taskdef.json
ecs-task-env-extractor --file taskdef.json
```

## Behavior notes

- Only the plain `environment` array is extracted. `secrets` (SSM / Secrets
  Manager references) are intentionally **ignored**, since their values are not
  present in the task definition.
- Variable order from the task definition is preserved.
- Values are quoted (and escaped) only when necessary — when they are empty or
  contain whitespace, control characters, or any of `# = " ' \ $`.
- The output file is never overwritten unless `--force` is given.
