use std::io::Write;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use clap::{ArgGroup, Parser};
use serde::Deserialize;

/// Extract environment variables from an ECS task definition into a .env file.
#[derive(Parser)]
#[command(version, about)]
#[command(group(
    ArgGroup::new("source").required(true).multiple(false).args(["file", "task_def"])
))]
struct Cli {
    /// Path to a local task definition JSON file
    /// (raw, or the output of `aws ecs describe-task-definition`).
    #[arg(long, group = "source")]
    file: Option<PathBuf>,

    /// ECS task definition to fetch from AWS: family, family:revision, or ARN.
    #[arg(long, group = "source")]
    task_def: Option<String>,

    /// Container name to extract (defaults to the first container).
    #[arg(long)]
    container: Option<String>,

    /// Output path; use "-" for stdout.
    #[arg(long, short, default_value = ".env")]
    output: String,

    /// AWS region (only used with --task-def; otherwise the default chain is used).
    #[arg(long)]
    region: Option<String>,

    /// Overwrite the output file if it already exists.
    #[arg(long)]
    force: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TaskDefinition {
    #[serde(default)]
    container_definitions: Vec<ContainerDefinition>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ContainerDefinition {
    name: String,
    #[serde(default)]
    environment: Vec<EnvVar>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct EnvVar {
    name: String,
    value: String,
}

/// Read and parse a task definition from a local JSON file, handling both the
/// raw shape (`containerDefinitions` at the top level) and the
/// `describe-task-definition` shape (`{ "taskDefinition": { ... } }`).
fn load_from_file(path: &Path) -> Result<TaskDefinition> {
    let text = std::fs::read_to_string(path)
        .with_context(|| format!("failed to read {}", path.display()))?;
    let mut value: serde_json::Value = serde_json::from_str(&text)
        .with_context(|| format!("{} is not valid JSON", path.display()))?;
    if let Some(td) = value.get_mut("taskDefinition") {
        value = td.take();
    }
    serde_json::from_value(value)
        .with_context(|| format!("{} is not a valid ECS task definition", path.display()))
}

/// Fetch a task definition from AWS and map it into our model.
async fn load_from_aws(task_def: &str, region: Option<String>) -> Result<TaskDefinition> {
    let mut loader = aws_config::defaults(aws_config::BehaviorVersion::latest());
    if let Some(region) = region {
        loader = loader.region(aws_config::Region::new(region));
    }
    let config = loader.load().await;
    let client = aws_sdk_ecs::Client::new(&config);

    let resp = client
        .describe_task_definition()
        .task_definition(task_def)
        .send()
        .await
        .with_context(|| format!("failed to describe task definition {task_def:?}"))?;

    let td = resp
        .task_definition()
        .context("AWS returned no task definition")?;

    let container_definitions = td
        .container_definitions()
        .iter()
        .map(|c| ContainerDefinition {
            name: c.name().unwrap_or_default().to_string(),
            environment: c
                .environment()
                .iter()
                .filter_map(|kv| {
                    Some(EnvVar {
                        name: kv.name()?.to_string(),
                        value: kv.value().unwrap_or_default().to_string(),
                    })
                })
                .collect(),
        })
        .collect();

    Ok(TaskDefinition {
        container_definitions,
    })
}

/// Pick the requested container, or the first one when none is named.
fn select_container<'a>(
    td: &'a TaskDefinition,
    name: &Option<String>,
) -> Result<&'a ContainerDefinition> {
    if td.container_definitions.is_empty() {
        bail!("task definition has no container definitions");
    }
    match name {
        Some(name) => td
            .container_definitions
            .iter()
            .find(|c| &c.name == name)
            .with_context(|| {
                let available: Vec<&str> = td
                    .container_definitions
                    .iter()
                    .map(|c| c.name.as_str())
                    .collect();
                format!(
                    "no container named {name:?}; available: {}",
                    available.join(", ")
                )
            }),
        None => Ok(&td.container_definitions[0]),
    }
}

/// Render a value for a .env file, quoting and escaping only when necessary.
fn format_value(value: &str) -> String {
    let needs_quoting = value.is_empty()
        || value
            .chars()
            .any(|c| c.is_whitespace() || c.is_control() || matches!(c, '#' | '=' | '"' | '\'' | '\\' | '$'));
    if !needs_quoting {
        return value.to_string();
    }
    let mut out = String::with_capacity(value.len() + 2);
    out.push('"');
    for c in value.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            _ => out.push(c),
        }
    }
    out.push('"');
    out
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();

    let td = if let Some(file) = &cli.file {
        load_from_file(file)?
    } else if let Some(task_def) = &cli.task_def {
        load_from_aws(task_def, cli.region.clone()).await?
    } else {
        unreachable!("clap's arg group guarantees exactly one source");
    };

    let container = select_container(&td, &cli.container)?;

    let content: String = container
        .environment
        .iter()
        .map(|e| format!("{}={}\n", e.name, format_value(&e.value)))
        .collect();

    if cli.output == "-" {
        let stdout = std::io::stdout();
        let mut handle = stdout.lock();
        handle.write_all(content.as_bytes())?;
        handle.flush()?;
    } else {
        let path = Path::new(&cli.output);
        if path.exists() && !cli.force {
            bail!("{} already exists; use --force to overwrite", cli.output);
        }
        std::fs::write(path, &content)
            .with_context(|| format!("failed to write {}", cli.output))?;
        eprintln!(
            "Wrote {} variable(s) from container {:?} to {}",
            container.environment.len(),
            container.name,
            cli.output
        );
        if container.environment.is_empty() {
            eprintln!("note: container {:?} has no environment variables", container.name);
        }
    }

    Ok(())
}
