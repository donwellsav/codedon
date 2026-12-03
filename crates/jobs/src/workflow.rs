//! `workflow/2` definitions, validated DAGs, templates, the run/gate machine and the receipt.
//!
//! ## Format
//!
//! Definitions are **JSON files** (`schema:"workflow/2"`) parsed with `deny_unknown_fields` at
//! every level. They are loaded from the app bundle, `<data-dir>/workflows/` or a trusted
//! workspace's `.codedon/workflows/`; **no route accepts an operator-supplied definition**
//! (research B3 §5.1). Validation returns **every** error with a stable code, and an invalid
//! definition can never run (`409 workflow_invalid`).
//!
//! ## The DAG
//!
//! `needs` names existing, distinct steps. A topological sort must succeed (`needs_cycle` names
//! the cycle), and a template may read only `inputs`, `root`, `run`, `workspace` and **ancestors of
//! the referencing step** (the ancestor closure of `needs`). That preserves the old "a cycle
//! cannot be expressed" property while permitting diamonds.
//!
//! ## Gates and resume
//!
//! A `gate` step blocks the run durably (`awaiting_gate`). The gate record is bound to
//! `{run, step, definition_sha256, inputs_sha256, nonce}`, has a TTL (24 h default), a deny reason
//! and no "always allow". A pending gate survives a restart; recovery marks the run `interrupted`
//! and resume re-enters the same gate (same nonce) or refuses.
//!
//! Resume is allowed only when every unfinished step is `"resume":"safe"` (or is a `gate`, which is
//! safe by construction); otherwise the caller gets [`MachineError::ResumeUnsafe`] with the unsafe
//! step ids, and the honest option is a **new** run linked by `resumed_from`. There is no circuit
//! breaker and no automatic retry: replaying a side effect is a guess.
//!
//! ## Receipts
//!
//! A finished run writes `workflow-receipt/1` (the old shape, the UI contract) with additive
//! `gates`, `resume` and `engine.contract_revision` fields. It is **not** a `receipt/2`: a run is a
//! record, not a claim/verdict (A6).

use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use codedon_model::Timestamp;
use serde::{Deserialize, Serialize};
use sha2::Digest as _;

/// The schema string of a definition.
pub const WORKFLOW_SCHEMA: &str = "workflow/2";
/// The schema string of a receipt.
pub const RECEIPT_SCHEMA: &str = "workflow-receipt/1";
/// The maximum step count.
pub const MAX_STEPS: usize = 64;
/// The maximum output count.
pub const MAX_OUTPUTS: usize = 32;
/// The maximum input count.
pub const MAX_INPUTS: usize = 16;
/// The maximum artifact count per run.
pub const MAX_ARTIFACTS: usize = 256;
/// The maximum artifact bytes per run (4 GiB).
pub const MAX_ARTIFACT_BYTES: u64 = 4 * 1024 * 1024 * 1024;
/// The per-step wall clock bound (30 min).
pub const MAX_STEP_TIMEOUT_S: u64 = 1_800;
/// The default per-step timeout.
pub const DEFAULT_STEP_TIMEOUT_S: u64 = 300;
/// The run wall clock (2 h).
pub const MAX_RUN_SECONDS: u64 = 2 * 60 * 60;
/// The default gate TTL (24 h).
pub const DEFAULT_GATE_TTL_S: u64 = 24 * 60 * 60;
/// The maximum argv entries in a step.
pub const MAX_STEP_ARGV: usize = 64;

/// One validation/loading error: a stable code and a sentence.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkflowError {
    /// The stable code (`duplicate_id`, `needs_cycle`, …).
    pub code: String,
    /// The step id, when the error is about one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step: Option<String>,
    /// A user-facing sentence.
    pub message: String,
}

impl WorkflowError {
    fn new(code: &'static str, step: Option<&str>, message: impl Into<String>) -> Self {
        Self {
            code: code.to_string(),
            step: step.map(str::to_string),
            message: message.into(),
        }
    }
}

/// A workflow definition, exactly as the file carries it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkflowDefinition {
    /// Always `workflow/2`.
    pub schema: String,
    /// The stable definition id.
    pub id: String,
    /// A human name.
    pub name: String,
    /// One line of description.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Typed inputs.
    #[serde(default)]
    pub inputs: Vec<WorkflowInput>,
    /// The steps.
    pub steps: Vec<WorkflowStep>,
    /// The declared outputs.
    #[serde(default)]
    pub outputs: Vec<WorkflowOutput>,
    /// The pre-run confirmation (old semantics).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confirm: Option<String>,
    /// Author notes carried into the receipt.
    #[serde(default)]
    pub notes: Vec<String>,
}

/// The type of a workflow input.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InputType {
    /// A registered root id (`root`).
    Root,
    /// Free text.
    String,
    /// A boolean.
    Bool,
    /// One of `choices`.
    Choice,
    /// A number.
    Number,
}

/// One declared input.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkflowInput {
    /// The input id.
    pub id: String,
    /// The type.
    #[serde(rename = "type")]
    pub input_type: InputType,
    /// Whether the input must be supplied.
    #[serde(default)]
    pub required: bool,
    /// The allowed values for `choice`.
    #[serde(default)]
    pub choices: Vec<String>,
    /// The default value, when one exists.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default: Option<serde_json::Value>,
}

/// The executor a step uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StepKind {
    /// One argv child through the job runner.
    Command,
    /// One argv child plus a detection/version probe.
    Tool,
    /// A closed-registry engine service call.
    Route,
    /// Write one rendered document into the run directory.
    Notify,
    /// The check runner (cargo check/test/clippy).
    Check,
    /// A durable human approval.
    Gate,
}

/// How a step may be resumed after an interruption.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ResumeMode {
    /// Restart the step (default: replaying a side effect is a guess).
    #[default]
    Restart,
    /// Safe to replay.
    Safe,
}

/// One step.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkflowStep {
    /// The step id.
    pub id: String,
    /// The executor.
    pub kind: StepKind,
    /// A display label.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// The DAG dependencies.
    #[serde(default)]
    pub needs: Vec<String>,
    /// The per-step timeout (seconds; 1..=1800).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_s: Option<u64>,
    /// A failed step is `skipped` with a note instead of failing the run.
    #[serde(default)]
    pub optional: bool,
    /// The resume mode.
    #[serde(default)]
    pub resume: ResumeMode,
    /// Produced artifacts (id + path template).
    #[serde(default)]
    pub produces: Vec<ProducedArtifact>,
    /// The `command`/`tool` block.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<CommandBlock>,
    /// The `route` block.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub route: Option<RouteBlock>,
    /// The `notify` block.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notify: Option<NotifyBlock>,
    /// The `check` block.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub check: Option<CheckBlock>,
    /// The `gate` block.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gate: Option<GateBlock>,
    /// The old-style `args` template map (step inputs).
    #[serde(default)]
    pub args: BTreeMap<String, String>,
    /// Extra environment names (values never persisted).
    #[serde(default)]
    pub env: BTreeMap<String, String>,
}

/// One artifact a step declares it produces.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProducedArtifact {
    /// The artifact id.
    pub id: String,
    /// A path template (run-relative or confined-absolute).
    pub path: String,
}

/// The `command`/`tool` executor's data.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CommandBlock {
    /// The argv (argv only; no shell).
    pub argv: Vec<String>,
    /// `root`, `run` or a template resolving inside them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    /// A bounded detection probe for `tool` steps (`<program> --version`).
    #[serde(default)]
    pub detect: Vec<String>,
}

/// The `route` executor's data: a closed-registry service id and its arguments.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RouteBlock {
    /// The allowlisted route id (`git.status`, `workspace.reindex`, …).
    pub id: String,
    /// The arguments, as templates.
    #[serde(default)]
    pub args: BTreeMap<String, String>,
}

/// The `notify` executor's data.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NotifyBlock {
    /// The renderer name (`plan`, `port`, `scratchpad`, `summary`).
    pub render: String,
    /// The run-relative output path.
    pub path: String,
    /// The sources (validated templates) the renderer reads.
    #[serde(default)]
    pub sources: BTreeMap<String, String>,
}

/// The `check` executor's data.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CheckBlock {
    /// `check`, `test` or `clippy`.
    #[serde(default = "default_check_kind")]
    pub kind: String,
    /// The package filter.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub package: Option<String>,
    /// Add `-D warnings` (clippy only).
    #[serde(default)]
    pub deny_warnings: bool,
}

fn default_check_kind() -> String {
    "check".to_string()
}

/// The `gate` executor's data.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GateBlock {
    /// The question shown to the user.
    pub prompt: String,
    /// The TTL in seconds (24 h default).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ttl_s: Option<u64>,
}

/// One declared output.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkflowOutput {
    /// The output id.
    pub id: String,
    /// A path template.
    pub path: String,
    /// A display label.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

/// A definition that passed validation, with its computed facts.
#[derive(Debug, Clone, PartialEq)]
pub struct ValidatedWorkflow {
    /// The definition.
    pub definition: WorkflowDefinition,
    /// The SHA-256 of the canonical definition JSON.
    pub definition_sha256: String,
    /// The topological order.
    pub order: Vec<String>,
    /// `step → ancestors` (its transitive `needs`).
    pub ancestors: BTreeMap<String, BTreeSet<String>>,
}

impl ValidatedWorkflow {
    /// The step by id.
    #[must_use]
    pub fn step(&self, id: &str) -> Option<&WorkflowStep> {
        self.definition.steps.iter().find(|step| step.id == id)
    }
}

/// The route ids a `route` step may name (the closed registry; the engine implements them).
pub const ROUTE_ALLOWLIST: &[&str] = &[
    "workspace.reindex",
    "git.status",
    "receipt.seal",
    "library.verify",
];

/// The arguments each closed-registry route accepts (definition-time validation).
///
/// A route id that is not listed here has no arguments (the executor reads the run/step context
/// instead), so an argument on it is a definition error rather than silently ignored input.
#[must_use]
pub fn route_arguments(route_id: &str) -> &'static [&'static str] {
    match route_id {
        // Seals the run's owned receipt through the B2 store: the configured/receipt id, the claim
        // the caller states, the planned check argv, imported evidence, and the signing key id.
        "receipt.seal" => &["receipt_id", "claim", "checks", "evidence", "key_id"],
        // Runs the B1 library verification for the configured root and (optionally) an entry set.
        "library.verify" => &["entries", "root"],
        _ => &[],
    }
}

/// The renderers a `notify` step may name.
pub const NOTIFY_RENDERERS: &[&str] = &["plan", "port", "scratchpad", "summary", "scrap-project"];

/// Parse and validate a definition. Every error is returned (never just the first).
pub fn load_definition(text: &str) -> Result<ValidatedWorkflow, Vec<WorkflowError>> {
    let mut errors = Vec::new();
    let definition: WorkflowDefinition = match serde_json::from_str(text) {
        Ok(definition) => definition,
        Err(error) => {
            let code = if error.to_string().contains("unknown field") {
                "unknown_field"
            } else if error.to_string().contains("missing field") {
                "missing_field"
            } else {
                "bad_json"
            };
            return Err(vec![WorkflowError::new(code, None, error.to_string())]);
        }
    };
    if definition.schema != WORKFLOW_SCHEMA {
        errors.push(WorkflowError::new(
            "bad_schema",
            None,
            format!(
                "the definition schema is {:?}, expected {WORKFLOW_SCHEMA:?}",
                definition.schema
            ),
        ));
    }
    if definition.id.trim().is_empty() {
        errors.push(WorkflowError::new(
            "missing_id",
            None,
            "the definition id is empty",
        ));
    }
    if definition.steps.is_empty() {
        errors.push(WorkflowError::new(
            "no_steps",
            None,
            "a workflow needs at least one step",
        ));
    }
    if definition.steps.len() > MAX_STEPS {
        errors.push(WorkflowError::new(
            "too_many_steps",
            None,
            format!("{} steps; the limit is {MAX_STEPS}", definition.steps.len()),
        ));
    }
    if definition.inputs.len() > MAX_INPUTS {
        errors.push(WorkflowError::new(
            "too_many_inputs",
            None,
            "input limit is 16",
        ));
    }
    if definition.outputs.len() > MAX_OUTPUTS {
        errors.push(WorkflowError::new(
            "too_many_outputs",
            None,
            "output limit is 32",
        ));
    }
    let mut seen_steps = BTreeSet::new();
    let mut seen_inputs = BTreeSet::new();
    for input in &definition.inputs {
        if !seen_inputs.insert(input.id.clone()) {
            errors.push(WorkflowError::new(
                "duplicate_input",
                None,
                format!("duplicate input id {:?}", input.id),
            ));
        }
        if input.input_type == InputType::Choice && input.choices.is_empty() {
            errors.push(WorkflowError::new(
                "bad_choice",
                None,
                format!("input {:?} is a choice with no choices", input.id),
            ));
        }
    }
    let has_root_input = definition
        .inputs
        .iter()
        .any(|input| input.input_type == InputType::Root);
    if !has_root_input {
        errors.push(WorkflowError::new(
            "missing_root_input",
            None,
            "a workflow needs one `root` input",
        ));
    }
    for step in &definition.steps {
        if !seen_steps.insert(step.id.clone()) {
            errors.push(WorkflowError::new(
                "duplicate_id",
                Some(&step.id),
                format!("duplicate step id {:?}", step.id),
            ));
            continue;
        }
        validate_step(step, &seen_steps, &definition, &mut errors);
    }
    // `needs` must name existing steps and no cycle may exist.
    let step_ids: BTreeSet<String> = seen_steps.iter().cloned().collect();
    let mut edges: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for step in &definition.steps {
        let mut needs = Vec::new();
        for need in &step.needs {
            if !step_ids.contains(need) {
                errors.push(WorkflowError::new(
                    "missing_needs",
                    Some(&step.id),
                    format!("step {:?} needs unknown step {need:?}", step.id),
                ));
            } else {
                needs.push(need.clone());
            }
        }
        edges.insert(step.id.clone(), needs);
    }
    let order = match topological_order(&edges) {
        Ok(order) => order,
        Err(cycle) => {
            errors.push(WorkflowError::new(
                "needs_cycle",
                None,
                format!("needs form a cycle: {}", cycle.join(" -> ")),
            ));
            Vec::new()
        }
    };
    let mut ancestors: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for id in &order {
        let mut closure = BTreeSet::new();
        if let Some(needs) = edges.get(id) {
            for need in needs {
                closure.insert(need.clone());
                if let Some(parent) = ancestors.get(need) {
                    closure.extend(parent.iter().cloned());
                }
            }
        }
        ancestors.insert(id.clone(), closure);
    }
    // Template references: only the ancestors of the referencing step.
    let mut seen_outputs = BTreeSet::new();
    for output in &definition.outputs {
        if !seen_outputs.insert(output.id.clone()) {
            errors.push(WorkflowError::new(
                "duplicate_output",
                None,
                format!("duplicate output id {:?}", output.id),
            ));
        }
        if let Err(error) = validate_template(&output.path, None, &definition) {
            errors.push(error);
        }
    }
    for step in &definition.steps {
        let step_ancestors = ancestors.get(&step.id).cloned().unwrap_or_default();
        validate_step_templates(step, &step_ancestors, &definition, &mut errors);
    }
    if !errors.is_empty() {
        return Err(errors);
    }
    let definition_sha256 = canonical_sha256(&definition);
    Ok(ValidatedWorkflow {
        definition,
        definition_sha256,
        order,
        ancestors,
    })
}

fn validate_step(
    step: &WorkflowStep,
    seen: &BTreeSet<String>,
    definition: &WorkflowDefinition,
    errors: &mut Vec<WorkflowError>,
) {
    let required_block = match step.kind {
        StepKind::Command | StepKind::Tool => step.command.as_ref().map(|_| ()),
        StepKind::Route => step.route.as_ref().map(|_| ()),
        StepKind::Notify => step.notify.as_ref().map(|_| ()),
        StepKind::Check => step.check.as_ref().map(|_| ()),
        StepKind::Gate => step.gate.as_ref().map(|_| ()),
    };
    if required_block.is_none() {
        errors.push(WorkflowError::new(
            "unknown_executor",
            Some(&step.id),
            format!(
                "step {:?} is `{}` but has no matching block",
                step.id,
                step.kind_name()
            ),
        ));
    }
    if step.kind != StepKind::Command && step.kind != StepKind::Tool && step.command.is_some() {
        errors.push(WorkflowError::new(
            "unknown_executor",
            Some(&step.id),
            format!(
                "step {:?} has a `command` block its kind does not use",
                step.id
            ),
        ));
    }
    if let Some(timeout) = step.timeout_s
        && !(1..=MAX_STEP_TIMEOUT_S).contains(&timeout)
    {
        errors.push(WorkflowError::new(
            "bad_timeout",
            Some(&step.id),
            format!("timeout_s {timeout} is outside 1..={MAX_STEP_TIMEOUT_S}"),
        ));
    }
    if let Some(command) = &step.command {
        if command.argv.is_empty() || command.argv.len() > MAX_STEP_ARGV {
            errors.push(WorkflowError::new(
                "bad_argv",
                Some(&step.id),
                format!("argv must have 1..={MAX_STEP_ARGV} entries"),
            ));
        }
        for argument in &command.argv {
            if argument.len() > 4_096 || argument.contains('\0') {
                errors.push(WorkflowError::new(
                    "bad_argv",
                    Some(&step.id),
                    "an argv entry is too long or contains a NUL",
                ));
                break;
            }
        }
        if command.argv.iter().any(|argument| {
            argument == "-c" || argument == "/c" || argument == "sh" || argument == "bash"
        }) && command.argv.first().map(String::as_str) != Some("cargo")
        {
            errors.push(WorkflowError::new(
                "bad_argv",
                Some(&step.id),
                "a definition cannot ask for a shell; a workflow step is an argv list",
            ));
        }
        if step.kind == StepKind::Tool {
            if command.detect.is_empty() {
                errors.push(WorkflowError::new(
                    "bad_detection",
                    Some(&step.id),
                    "a `tool` step needs a detection argv (`<program> --version`)",
                ));
            }
        } else if !command.detect.is_empty() {
            errors.push(WorkflowError::new(
                "bad_detection",
                Some(&step.id),
                "only a `tool` step may carry `detect`",
            ));
        }
        if let Some(cwd) = &command.cwd
            && !(cwd == "root" || cwd == "run")
            && !cwd.contains("{{")
        {
            errors.push(WorkflowError::new(
                "unsafe_path",
                Some(&step.id),
                "cwd must be `root`, `run` or a template resolving inside them",
            ));
        }
    }
    if let Some(route) = &step.route {
        if !ROUTE_ALLOWLIST.contains(&route.id.as_str()) {
            errors.push(WorkflowError::new(
                "unknown_route",
                Some(&step.id),
                format!("route {:?} is not in the engine allowlist", route.id),
            ));
        } else {
            // The closed registry's arguments are typed data, not free-form input: an unknown
            // argument would be silently ignored by the executor, so it is a definition error.
            let accepted = route_arguments(&route.id);
            for argument in route.args.keys() {
                if !accepted.contains(&argument.as_str()) {
                    errors.push(WorkflowError::new(
                        "unknown_route_argument",
                        Some(&step.id),
                        format!(
                            "route {:?} does not accept the argument {:?} (accepted: {accepted:?})",
                            route.id, argument
                        ),
                    ));
                }
            }
        }
    }
    if let Some(notify) = &step.notify {
        if !NOTIFY_RENDERERS.contains(&notify.render.as_str()) {
            errors.push(WorkflowError::new(
                "unknown_renderer",
                Some(&step.id),
                format!("renderer {:?} is not one this build knows", notify.render),
            ));
        }
        if !safe_run_relative(&notify.path) {
            errors.push(WorkflowError::new(
                "unsafe_path",
                Some(&step.id),
                "notify.path must be run-relative and must not be absolute, `..`, VCS or .codedon",
            ));
        }
    }
    if let Some(check) = &step.check
        && !matches!(check.kind.as_str(), "check" | "test" | "clippy")
    {
        errors.push(WorkflowError::new(
            "unknown_check",
            Some(&step.id),
            format!("check kind {:?} is not check/test/clippy", check.kind),
        ));
    }
    if let Some(gate) = &step.gate {
        if gate.prompt.trim().is_empty() {
            errors.push(WorkflowError::new(
                "bad_gate",
                Some(&step.id),
                "a gate needs a prompt",
            ));
        }
        if let Some(ttl) = gate.ttl_s
            && ttl == 0
        {
            errors.push(WorkflowError::new(
                "bad_gate",
                Some(&step.id),
                "a gate TTL must be positive",
            ));
        }
    }
    // `needs_confirmation` on a step is refused: the pre-run `confirm` is the only confirmation.
    if definition.confirm.is_some() && step.kind == StepKind::Tool && step.command.is_none() {
        errors.push(WorkflowError::new(
            "tool_needs_confirmation",
            Some(&step.id),
            "a tool step is defined by its argv; use the definition-level confirm",
        ));
    }
    if let Some(need) = step.needs.iter().find(|need| !seen.contains(*need))
        && step.needs.iter().any(|other| other == need)
    {
        // unreachable guard: kept explicit so the stable code path is visible
        let _ = need;
    }
}

fn validate_step_templates(
    step: &WorkflowStep,
    ancestors: &BTreeSet<String>,
    definition: &WorkflowDefinition,
    errors: &mut Vec<WorkflowError>,
) {
    let mut check = |template: &str, what: &str| {
        if let Err(error) = validate_template(template, Some(ancestors), definition) {
            let mut error = error;
            error.step = Some(step.id.clone());
            error.message = format!("{what}: {}", error.message);
            errors.push(error);
        }
    };
    if let Some(command) = &step.command {
        for argument in &command.argv {
            check(argument, "argv");
        }
        if let Some(cwd) = &command.cwd {
            check(cwd, "cwd");
        }
    }
    if let Some(route) = &step.route {
        for argument in route.args.values() {
            check(argument, "route argument");
        }
    }
    if let Some(notify) = &step.notify {
        check(&notify.path, "notify.path");
        for source in notify.sources.values() {
            check(source, "notify source");
        }
    }
    for argument in step.args.values() {
        check(argument, "args");
    }
    for produced in &step.produces {
        check(&produced.path, "produces.path");
    }
}

fn topological_order(edges: &BTreeMap<String, Vec<String>>) -> Result<Vec<String>, Vec<String>> {
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Mark {
        New,
        Visiting,
        Done,
    }
    fn visit(
        id: &str,
        edges: &BTreeMap<String, Vec<String>>,
        marks: &mut BTreeMap<String, Mark>,
        stack: &mut Vec<String>,
        order: &mut Vec<String>,
    ) -> Result<(), Vec<String>> {
        match marks.get(id).copied().unwrap_or(Mark::New) {
            Mark::Done => return Ok(()),
            Mark::Visiting => {
                let start = stack.iter().position(|entry| entry == id).unwrap_or(0);
                let mut cycle = stack[start..].to_vec();
                cycle.push(id.to_string());
                return Err(cycle);
            }
            Mark::New => {}
        }
        marks.insert(id.to_string(), Mark::Visiting);
        stack.push(id.to_string());
        for need in edges.get(id).cloned().unwrap_or_default() {
            visit(&need, edges, marks, stack, order)?;
        }
        stack.pop();
        marks.insert(id.to_string(), Mark::Done);
        order.push(id.to_string());
        Ok(())
    }
    let mut marks = BTreeMap::new();
    let mut order = Vec::new();
    let mut stack = Vec::new();
    for id in edges.keys() {
        visit(id, edges, &mut marks, &mut stack, &mut order)?;
    }
    Ok(order)
}

/// Whether a path is a safe run-relative document path.
#[must_use]
pub fn safe_run_relative(path: &str) -> bool {
    if path.is_empty() || path.starts_with('/') || path.contains('\\') || path.contains(':') {
        return false;
    }
    let normalized = path.to_ascii_lowercase();
    if normalized.starts_with(".git/") || normalized.starts_with(".codedon/") {
        return false;
    }
    path.split('/').all(|segment| {
        !segment.is_empty() && segment != "." && segment != ".." && !segment.contains('\0')
    })
}

/// Validate one template string against the allowed reference space.
pub fn validate_template(
    template: &str,
    ancestors: Option<&BTreeSet<String>>,
    definition: &WorkflowDefinition,
) -> Result<(), WorkflowError> {
    let mut inputs = BTreeSet::new();
    inputs.extend(definition.inputs.iter().map(|input| input.id.clone()));
    let mut rest = template;
    while let Some(open) = rest.find("{{") {
        let after = &rest[open + 2..];
        let Some(close) = after.find("}}") else {
            return Err(WorkflowError::new(
                "bad_template",
                None,
                "an unterminated `{{` in the template",
            ));
        };
        let expression = after[..close].trim();
        rest = &after[close + 2..];
        let Some(first) = expression.split('.').next() else {
            continue;
        };
        match first {
            "root" | "run" | "workspace" | "engine" => {}
            "inputs" => {
                let Some(id) = expression.split('.').nth(1) else {
                    return Err(WorkflowError::new(
                        "bad_template",
                        None,
                        "`inputs` needs an input id",
                    ));
                };
                if !inputs.contains(id) {
                    return Err(WorkflowError::new(
                        "bad_template",
                        None,
                        format!("template references unknown input {id:?}"),
                    ));
                }
            }
            "steps" => {
                let Some(step) = expression.split('.').nth(1) else {
                    return Err(WorkflowError::new(
                        "bad_template",
                        None,
                        "`steps` needs a step id",
                    ));
                };
                if definition
                    .steps
                    .iter()
                    .all(|candidate| candidate.id != step)
                {
                    return Err(WorkflowError::new(
                        "forward_reference",
                        None,
                        format!("template references unknown step {step:?}"),
                    ));
                }
                if let Some(ancestors) = ancestors
                    && !ancestors.contains(step)
                {
                    return Err(WorkflowError::new(
                        "forward_reference",
                        None,
                        format!(
                            "template step cannot reference {step:?}: only ancestors are readable"
                        ),
                    ));
                }
            }
            other => {
                return Err(WorkflowError::new(
                    "bad_template",
                    None,
                    format!("template reference {other:?} is not inputs/root/run/workspace/steps"),
                ));
            }
        }
    }
    Ok(())
}

/// A template context: the values a definition may read.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TemplateContext {
    /// Input values.
    pub inputs: BTreeMap<String, serde_json::Value>,
    /// The root label.
    pub root: serde_json::Value,
    /// The run directory path.
    pub run: serde_json::Value,
    /// The workspace label.
    pub workspace: serde_json::Value,
    /// Engine facts.
    pub engine: serde_json::Value,
    /// Completed step results, keyed by step id.
    pub steps: BTreeMap<String, serde_json::Value>,
}

/// Render one template: a whole-string expression keeps its native type; an embedded one is
/// rendered as text (`true`, compact JSON for objects) and always yields a string.
pub fn render_template(
    template: &str,
    context: &TemplateContext,
) -> Result<serde_json::Value, String> {
    let segments = split_template(template)?;
    if segments.len() == 1
        && let TemplateSegment::Expression(expression) = &segments[0]
    {
        return resolve(expression, context);
    }
    let mut out = String::new();
    for segment in segments {
        match segment {
            TemplateSegment::Literal(text) => out.push_str(&text),
            TemplateSegment::Expression(expression) => {
                let value = resolve(&expression, context)?;
                match value {
                    serde_json::Value::String(text) => out.push_str(&text),
                    serde_json::Value::Null => {}
                    other => out.push_str(
                        &serde_json::to_string(&other).map_err(|error| error.to_string())?,
                    ),
                }
            }
        }
    }
    Ok(serde_json::Value::String(out))
}

/// Render a template and require a string.
pub fn render_string(template: &str, context: &TemplateContext) -> Result<String, String> {
    match render_template(template, context)? {
        serde_json::Value::String(text) => Ok(text),
        other => Ok(other.to_string()),
    }
}

enum TemplateSegment {
    Literal(String),
    Expression(String),
}

fn split_template(template: &str) -> Result<Vec<TemplateSegment>, String> {
    let mut segments = Vec::new();
    let mut rest = template;
    while let Some(open) = rest.find("{{") {
        if open > 0 {
            segments.push(TemplateSegment::Literal(rest[..open].to_string()));
        }
        let after = &rest[open + 2..];
        let Some(close) = after.find("}}") else {
            return Err("unterminated `{{`".to_string());
        };
        segments.push(TemplateSegment::Expression(
            after[..close].trim().to_string(),
        ));
        rest = &after[close + 2..];
    }
    if !rest.is_empty() {
        segments.push(TemplateSegment::Literal(rest.to_string()));
    }
    Ok(segments)
}

fn resolve(expression: &str, context: &TemplateContext) -> Result<serde_json::Value, String> {
    let mut parts = expression.split('.');
    let head = parts.next().ok_or("empty expression")?;
    let mut current = match head {
        "inputs" => {
            let id = parts.next().ok_or("`inputs` needs an input id")?;
            context
                .inputs
                .get(id)
                .cloned()
                .ok_or_else(|| format!("unknown input {id:?}"))?
        }
        "steps" => {
            let id = parts.next().ok_or("`steps` needs a step id")?;
            let mut value = context
                .steps
                .get(id)
                .cloned()
                .ok_or_else(|| format!("step {id:?} has no result yet"))?;
            for part in parts {
                value = descend(value, part)?;
            }
            return Ok(value);
        }
        "root" => context.root.clone(),
        "run" => context.run.clone(),
        "workspace" => context.workspace.clone(),
        "engine" => context.engine.clone(),
        other => return Err(format!("unknown template root {other:?}")),
    };
    for part in parts {
        current = descend(current, part)?;
    }
    Ok(current)
}

fn descend(value: serde_json::Value, part: &str) -> Result<serde_json::Value, String> {
    match value {
        serde_json::Value::Object(map) => map
            .get(part)
            .cloned()
            .ok_or_else(|| format!("no field {part:?}")),
        serde_json::Value::Array(items) => {
            let index: usize = part
                .parse()
                .map_err(|_| format!("bad array index {part:?}"))?;
            items
                .get(index)
                .cloned()
                .ok_or_else(|| format!("array index {index} out of range"))
        }
        other => Err(format!("cannot read {part:?} from {other}")),
    }
}

/// The canonical JSON of a definition (used for `definition_sha256`).
#[must_use]
pub fn canonical_json(definition: &WorkflowDefinition) -> String {
    serde_json::to_string(definition).unwrap_or_default()
}

/// SHA-256 over the canonical definition JSON.
#[must_use]
pub fn canonical_sha256(definition: &WorkflowDefinition) -> String {
    let mut hasher = sha2::Sha256::new();
    hasher.update(canonical_json(definition).as_bytes());
    hex::encode(hasher.finalize())
}

/// SHA-256 over a canonical JSON value (inputs binding).
#[must_use]
pub fn sha256_json(value: &serde_json::Value) -> String {
    let mut hasher = sha2::Sha256::new();
    hasher.update(serde_json::to_string(value).unwrap_or_default().as_bytes());
    hex::encode(hasher.finalize())
}

impl WorkflowStep {
    fn kind_name(&self) -> &'static str {
        match self.kind {
            StepKind::Command => "command",
            StepKind::Tool => "tool",
            StepKind::Route => "route",
            StepKind::Notify => "notify",
            StepKind::Check => "check",
            StepKind::Gate => "gate",
        }
    }
}

// ── run state machine ────────────────────────────────────────────────────────────────────────

/// The run status.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunStatus {
    /// Accepted.
    Queued,
    /// Executing.
    Running,
    /// Blocked on a gate.
    AwaitingGate,
    /// Finished successfully.
    Succeeded,
    /// Finished with a failure.
    Failed,
    /// Cancelled.
    Cancelled,
    /// Recovery marked it (never a normal transition).
    Interrupted,
}

impl RunStatus {
    /// The wire string.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::Running => "running",
            Self::AwaitingGate => "awaiting_gate",
            Self::Succeeded => "succeeded",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
            Self::Interrupted => "interrupted",
        }
    }

    /// Whether the run is settled.
    #[must_use]
    pub const fn is_terminal(self) -> bool {
        matches!(
            self,
            Self::Succeeded | Self::Failed | Self::Cancelled | Self::Interrupted
        )
    }
}

/// The step status.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StepStatus {
    /// Not started.
    Pending,
    /// Executing.
    Running,
    /// Blocked on its gate.
    AwaitingGate,
    /// Succeeded.
    Succeeded,
    /// Failed.
    Failed,
    /// Skipped (optional step or unsafe resume).
    Skipped,
    /// Cancelled.
    Cancelled,
    /// Recovery marked it.
    Interrupted,
}

impl StepStatus {
    /// The wire string.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Running => "running",
            Self::AwaitingGate => "awaiting_gate",
            Self::Succeeded => "succeeded",
            Self::Failed => "failed",
            Self::Skipped => "skipped",
            Self::Cancelled => "cancelled",
            Self::Interrupted => "interrupted",
        }
    }

    /// Whether the step is settled.
    #[must_use]
    pub const fn is_terminal(self) -> bool {
        matches!(
            self,
            Self::Succeeded | Self::Failed | Self::Skipped | Self::Cancelled | Self::Interrupted
        )
    }
}

/// One step's run state.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StepRun {
    /// The step id.
    pub id: String,
    /// The status.
    pub status: StepStatus,
    /// When it started.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at: Option<String>,
    /// When it settled.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finished_at: Option<String>,
    /// The child's exit code, when it had one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i32>,
    /// A one-line note (skip reason, failure sentence).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// The produced artifacts.
    #[serde(default)]
    pub produces: Vec<String>,
    /// The step result JSON (bounded).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<serde_json::Value>,
    /// The attempt number (1 for the first run).
    pub attempt: u32,
}

impl StepRun {
    fn pending(id: &str) -> Self {
        Self {
            id: id.to_string(),
            status: StepStatus::Pending,
            started_at: None,
            finished_at: None,
            exit_code: None,
            note: None,
            produces: Vec::new(),
            result: None,
            attempt: 0,
        }
    }
}

/// The gate status.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GateStatus {
    /// Waiting for the user.
    Pending,
    /// Approved.
    Approved,
    /// Denied (a note is required).
    Denied,
    /// The TTL elapsed.
    Expired,
}

impl GateStatus {
    /// The wire string.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Approved => "approved",
            Self::Denied => "denied",
            Self::Expired => "expired",
        }
    }
}

/// One durable gate record.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Gate {
    /// `gate-<ulid>`.
    pub id: String,
    /// The run.
    pub run: String,
    /// The gate step id.
    pub step: String,
    /// The definition hash the approval is bound to.
    pub definition_sha256: String,
    /// The inputs hash the approval is bound to.
    pub inputs_sha256: String,
    /// The nonce that makes this gate unique.
    pub nonce: String,
    /// The status.
    pub status: GateStatus,
    /// The prompt.
    pub prompt: String,
    /// When it was created.
    pub created_at: String,
    /// When it expires.
    pub expires_at: String,
    /// When it was decided.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decided_at: Option<String>,
    /// The decider (`local`: single-user product).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decided_by: Option<String>,
    /// The deny reason (required for a deny).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// The action hash: `sha256(run\0step\0definition\0inputs\0nonce\0status)`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action_sha256: Option<String>,
}

impl Gate {
    /// The action hash a decision is bound to.
    #[must_use]
    pub fn action_sha256(&self, status: GateStatus) -> String {
        let mut hasher = sha2::Sha256::new();
        hasher.update(self.run.as_bytes());
        hasher.update([0]);
        hasher.update(self.step.as_bytes());
        hasher.update([0]);
        hasher.update(self.definition_sha256.as_bytes());
        hasher.update([0]);
        hasher.update(self.inputs_sha256.as_bytes());
        hasher.update([0]);
        hasher.update(self.nonce.as_bytes());
        hasher.update([0]);
        hasher.update(status.as_str().as_bytes());
        hex::encode(hasher.finalize())
    }
}

/// One workflow run.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkflowRun {
    /// `run-<ulid>`.
    pub id: String,
    /// The definition id.
    pub workflow: String,
    /// The definition hash.
    pub definition_sha256: String,
    /// The status.
    pub status: RunStatus,
    /// The resolved inputs.
    pub inputs: serde_json::Value,
    /// When created.
    pub created_at: String,
    /// When it started.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at: Option<String>,
    /// When it settled.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finished_at: Option<String>,
    /// The native job that hosts the run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub job_id: Option<String>,
    /// The run this one resumed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resumed_from: Option<String>,
    /// The resume mode used.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resume_mode: Option<String>,
    /// The step rows, in definition order.
    pub steps: Vec<StepRun>,
    /// The terminal error.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl WorkflowRun {
    /// The step row by id.
    #[must_use]
    pub fn step(&self, id: &str) -> Option<&StepRun> {
        self.steps.iter().find(|step| step.id == id)
    }

    fn step_mut(&mut self, id: &str) -> Option<&mut StepRun> {
        self.steps.iter_mut().find(|step| step.id == id)
    }
}

/// What the driver should do next.
#[derive(Debug, Clone, PartialEq)]
pub enum NextAction {
    /// Execute this step (the host runs the executor).
    Execute {
        /// The step id.
        step: String,
        /// The validated step.
        definition: WorkflowStep,
    },
    /// Show this gate; the run pauses until a decision.
    AwaitGate {
        /// The step id.
        step: String,
        /// The newly created (or re-entered) gate.
        gate: Gate,
    },
    /// The run is settled.
    Done {
        /// The terminal status.
        status: RunStatus,
    },
}

/// Why a run/machine operation was refused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum MachineError {
    /// The run is not in a state that allows the operation.
    #[error("the run is {status} and cannot {action}")]
    InvalidState {
        /// The run status.
        status: &'static str,
        /// The attempted action.
        action: &'static str,
    },
    /// A step was settled twice or out of order.
    #[error("step {step:?} is not running")]
    StepNotRunning {
        /// The step id.
        step: String,
    },
    /// Resume would replay a side effect.
    #[error("resume is unsafe: {unsafe_steps:?}")]
    ResumeUnsafe {
        /// The unstable step ids with reasons.
        unsafe_steps: Vec<UnsafeStep>,
    },
    /// A gate decision does not match the run's binding.
    #[error("the gate decision is not bound to this run: {reason}")]
    GateBinding {
        /// The sentence.
        reason: String,
    },
    /// A gate deny needs a note.
    #[error("a deny needs a note")]
    DenyNoteRequired,
    /// The run hit its wall clock.
    #[error("the run exceeded its 2 h wall clock")]
    RunTimeout,
}

/// One step that makes a resume unsafe.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UnsafeStep {
    /// The step id.
    pub id: String,
    /// Why it is unsafe.
    pub reason: String,
}

/// The step outcome the host reports back.
#[derive(Debug, Clone, PartialEq)]
pub enum StepOutcome {
    /// The step succeeded.
    Succeeded {
        /// The step result JSON (bounded by the host).
        result: serde_json::Value,
        /// Produced artifact paths (absolute).
        produces: Vec<String>,
        /// The exit code, when the step ran a child.
        exit_code: Option<i32>,
    },
    /// The step failed.
    Failed {
        /// A one-line sentence.
        note: String,
        /// The exit code, when the step ran a child.
        exit_code: Option<i32>,
    },
    /// The step was skipped (e.g. an optional tool is missing).
    Skipped {
        /// Why.
        note: String,
    },
    /// The executor refused the step with a stable code: the inputs/context it needs are absent or
    /// unusable, so it did not run. This is a typed refusal recorded in the step result, never a
    /// fake success and never a silent skip.
    Refused {
        /// The stable, machine-readable refusal code (`receipt_inputs_missing`, …).
        code: String,
        /// A user-facing sentence.
        note: String,
    },
}

/// The deterministic run machine. The engine drives it: `next` says what to do, the host executes
/// it, `complete` records the outcome. No executor runs inside this crate.
#[derive(Debug, Clone)]
pub struct WorkflowMachine {
    workflow: ValidatedWorkflow,
    run: WorkflowRun,
    gates: BTreeMap<String, Gate>,
    inputs_sha256: String,
    run_dir: String,
}

impl WorkflowMachine {
    /// Start a new run.
    pub fn start(
        workflow: ValidatedWorkflow,
        inputs: serde_json::Value,
        run_dir: String,
    ) -> Result<Self, Vec<WorkflowError>> {
        Self::start_with_id(
            format!("run-{}", uuid::Uuid::now_v7()),
            workflow,
            inputs,
            run_dir,
        )
    }

    /// Start a run with a caller-chosen id (the engine owns the run directory, so it must know the
    /// id before the machine builds its template context).
    pub fn start_with_id(
        id: String,
        workflow: ValidatedWorkflow,
        inputs: serde_json::Value,
        run_dir: String,
    ) -> Result<Self, Vec<WorkflowError>> {
        let mut errors = Vec::new();
        for input in &workflow.definition.inputs {
            let present = inputs.get(&input.id).is_some_and(|value| !value.is_null());
            if input.required && !present {
                errors.push(WorkflowError::new(
                    "missing_input",
                    None,
                    format!("required input {:?} was not supplied", input.id),
                ));
            }
        }
        if !errors.is_empty() {
            return Err(errors);
        }
        let inputs_sha256 = sha256_json(&inputs);
        let steps = workflow
            .definition
            .steps
            .iter()
            .map(|step| StepRun::pending(&step.id))
            .collect();
        let run = WorkflowRun {
            id,
            workflow: workflow.definition.id.clone(),
            definition_sha256: workflow.definition_sha256.clone(),
            status: RunStatus::Running,
            inputs,
            created_at: crate::now().format(),
            started_at: Some(crate::now().format()),
            finished_at: None,
            job_id: None,
            resumed_from: None,
            resume_mode: None,
            steps,
            error: None,
        };
        Ok(Self {
            workflow,
            run,
            gates: BTreeMap::new(),
            inputs_sha256,
            run_dir,
        })
    }

    /// Rebuild a machine from a persisted run (recovery/restart).
    pub fn resume_from(
        workflow: ValidatedWorkflow,
        run: WorkflowRun,
        gates: Vec<Gate>,
    ) -> Result<Self, MachineError> {
        if run.workflow != workflow.definition.id
            || run.definition_sha256 != workflow.definition_sha256
        {
            return Err(MachineError::GateBinding {
                reason: "the definition changed since the run started".to_string(),
            });
        }
        let mut map = BTreeMap::new();
        for gate in gates {
            map.insert(gate.step.clone(), gate);
        }
        if run.status == RunStatus::Interrupted {
            let mut machine = Self {
                workflow,
                inputs_sha256: sha256_json(&run.inputs),
                run,
                gates: map,
                run_dir: String::new(),
            };
            machine.refuse_unsafe_resume()?;
            machine.run.status = RunStatus::Running;
            machine.run.error = None;
            for step in &mut machine.run.steps {
                if matches!(step.status, StepStatus::Running | StepStatus::Interrupted) {
                    step.status = StepStatus::Pending;
                }
            }
            return Ok(machine);
        }
        Err(MachineError::InvalidState {
            status: run.status.as_str(),
            action: "resume",
        })
    }

    fn refuse_unsafe_resume(&self) -> Result<(), MachineError> {
        let unsafe_steps: Vec<UnsafeStep> = self
            .workflow
            .definition
            .steps
            .iter()
            .filter(|step| {
                let settled = self.run.step(&step.id).is_some_and(|run| {
                    run.status == StepStatus::Succeeded || run.status == StepStatus::Skipped
                });
                !settled
                    && step.kind != StepKind::Gate
                    && step.resume != ResumeMode::Safe
            })
            .map(|step| UnsafeStep {
                id: step.id.clone(),
                reason: format!(
                    "step is `{}` and not marked `resume:\"safe\"`; replaying it may repeat a side effect",
                    step.kind_name()
                ),
            })
            .collect();
        if unsafe_steps.is_empty() {
            Ok(())
        } else {
            Err(MachineError::ResumeUnsafe { unsafe_steps })
        }
    }

    /// The run row.
    #[must_use]
    pub fn run(&self) -> &WorkflowRun {
        &self.run
    }

    /// The definition.
    #[must_use]
    pub fn workflow(&self) -> &ValidatedWorkflow {
        &self.workflow
    }

    /// The gates.
    #[must_use]
    pub fn gates(&self) -> &BTreeMap<String, Gate> {
        &self.gates
    }

    /// The run directory (as recorded).
    #[must_use]
    pub fn run_dir(&self) -> &str {
        &self.run_dir
    }

    /// The template context for the current step.
    #[must_use]
    pub fn context(&self, step: Option<&str>) -> TemplateContext {
        let mut context = TemplateContext::default();
        if let serde_json::Value::Object(map) = &self.run.inputs {
            for (key, value) in map {
                context.inputs.insert(key.clone(), value.clone());
            }
        }
        let root_input = self
            .workflow
            .definition
            .inputs
            .iter()
            .find(|input| input.input_type == InputType::Root)
            .and_then(|input| context.inputs.get(&input.id).cloned());
        context.root = root_input.unwrap_or(serde_json::Value::Null);
        context.run = serde_json::Value::String(self.run_dir.clone());
        context.workspace = serde_json::Value::String(
            self.run
                .inputs
                .get("workspace")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("workspace:local")
                .to_string(),
        );
        context.engine = serde_json::json!({
            "name": "codedon",
            "contract_revision": 10,
        });
        let readable: BTreeSet<String> = step
            .and_then(|step| self.workflow.ancestors.get(step).cloned())
            .unwrap_or_default();
        for run in &self.run.steps {
            if readable.contains(&run.id) || step.is_none() {
                let mut value = serde_json::json!({
                    "status": run.status.as_str(),
                    "exit_code": run.exit_code,
                });
                if let Some(result) = &run.result {
                    value["result"] = result.clone();
                }
                let produces: BTreeMap<String, String> = run
                    .produces
                    .iter()
                    .map(|path| {
                        let id = std::path::Path::new(path)
                            .file_stem()
                            .and_then(|stem| stem.to_str())
                            .unwrap_or("artifact")
                            .to_string();
                        (id, path.clone())
                    })
                    .collect();
                value["produces"] = serde_json::to_value(produces).unwrap_or_default();
                context.steps.insert(run.id.clone(), value);
            }
        }
        context
    }

    /// The next action to take.
    pub fn next(&self) -> NextAction {
        if self.run.status.is_terminal() {
            return NextAction::Done {
                status: self.run.status,
            };
        }
        for id in &self.workflow.order {
            let Some(run) = self.run.step(id) else {
                continue;
            };
            if run.status.is_terminal() {
                continue;
            }
            let Some(step) = self.workflow.step(id) else {
                continue;
            };
            // A gate already pending: pause.
            if step.kind == StepKind::Gate
                && let Some(gate) = self.gates.get(id)
            {
                return match gate.status {
                    GateStatus::Pending => NextAction::AwaitGate {
                        step: id.clone(),
                        gate: gate.clone(),
                    },
                    GateStatus::Approved => NextAction::Execute {
                        step: id.clone(),
                        definition: step.clone(),
                    },
                    GateStatus::Denied | GateStatus::Expired => NextAction::Done {
                        status: RunStatus::Failed,
                    },
                };
            }
            // A gate with no record: the driver must create it (next returns AwaitGate after
            // `prepare_gate`). A pending gate whose TTL elapsed is expired.
            if step.kind == StepKind::Gate && !self.gates.contains_key(id) {
                return NextAction::AwaitGate {
                    step: id.clone(),
                    gate: Gate {
                        id: format!("gate-{}", uuid::Uuid::now_v7()),
                        run: self.run.id.clone(),
                        step: id.clone(),
                        definition_sha256: self.run.definition_sha256.clone(),
                        inputs_sha256: self.inputs_sha256.clone(),
                        nonce: uuid::Uuid::now_v7().to_string(),
                        status: GateStatus::Pending,
                        prompt: step
                            .gate
                            .as_ref()
                            .map(|gate| gate.prompt.clone())
                            .unwrap_or_default(),
                        created_at: crate::now().format(),
                        expires_at: crate::now().format(),
                        decided_at: None,
                        decided_by: None,
                        note: None,
                        action_sha256: None,
                    },
                };
            }
            return NextAction::Execute {
                step: id.clone(),
                definition: step.clone(),
            };
        }
        NextAction::Done {
            status: RunStatus::Succeeded,
        }
    }

    /// Register a gate the driver just created and pause the run.
    pub fn open_gate(&mut self, mut gate: Gate) -> Gate {
        let now = crate::now();
        let ttl = self
            .workflow
            .step(&gate.step)
            .and_then(|step| step.gate.as_ref())
            .and_then(|block| block.ttl_s)
            .unwrap_or(DEFAULT_GATE_TTL_S);
        gate.created_at = now.format();
        gate.expires_at = Timestamp::from_unix_millis(now.as_unix_millis() + (ttl as i64) * 1000)
            .map(|timestamp| timestamp.format())
            .unwrap_or_else(|_| now.format());
        gate.status = GateStatus::Pending;
        self.run.status = RunStatus::AwaitingGate;
        if let Some(step) = self.run.step_mut(&gate.step) {
            step.status = StepStatus::AwaitingGate;
        }
        self.gates.insert(gate.step.clone(), gate.clone());
        gate
    }

    /// Record a gate decision. The binding is checked against the run.
    pub fn decide_gate(
        &mut self,
        gate_id: &str,
        approve: bool,
        note: Option<&str>,
    ) -> Result<Gate, MachineError> {
        let Some((_, gate)) = self.gates.iter_mut().find(|(_, gate)| gate.id == gate_id) else {
            return Err(MachineError::GateBinding {
                reason: format!("gate {gate_id:?} is not part of this run"),
            });
        };
        if gate.run != self.run.id
            || gate.definition_sha256 != self.run.definition_sha256
            || gate.inputs_sha256 != self.inputs_sha256
        {
            return Err(MachineError::GateBinding {
                reason: "the definition/inputs the gate is bound to differ from the run"
                    .to_string(),
            });
        }
        if gate.status != GateStatus::Pending {
            return Err(MachineError::InvalidState {
                status: gate.status.as_str(),
                action: "decide the gate again",
            });
        }
        if !approve && note.unwrap_or_default().trim().is_empty() {
            return Err(MachineError::DenyNoteRequired);
        }
        let status = if approve {
            GateStatus::Approved
        } else {
            GateStatus::Denied
        };
        gate.status = status;
        gate.decided_at = Some(crate::now().format());
        gate.decided_by = Some("local".to_string());
        gate.note = note.map(str::to_string);
        gate.action_sha256 = Some(gate.action_sha256(status));
        let decided = gate.clone();
        if approve {
            if let Some(step) = self.run.step_mut(&decided.step) {
                step.status = StepStatus::Pending;
            }
            self.run.status = RunStatus::Running;
        }
        Ok(decided)
    }

    /// Mark a step running (before the host executes it).
    pub fn begin_step(&mut self, step_id: &str) -> Result<(), MachineError> {
        let Some(run) = self.run.step_mut(step_id) else {
            return Err(MachineError::StepNotRunning {
                step: step_id.to_string(),
            });
        };
        run.status = StepStatus::Running;
        run.started_at = Some(crate::now().format());
        run.attempt += 1;
        self.run.status = RunStatus::Running;
        Ok(())
    }

    /// Record a step outcome and apply the run rules: optional failures skip, required failures
    /// stop the run.
    pub fn complete_step(
        &mut self,
        step_id: &str,
        outcome: StepOutcome,
    ) -> Result<(), MachineError> {
        let optional = self
            .workflow
            .step(step_id)
            .map(|step| step.optional)
            .unwrap_or(false);
        let Some(run) = self.run.step_mut(step_id) else {
            return Err(MachineError::StepNotRunning {
                step: step_id.to_string(),
            });
        };
        run.finished_at = Some(crate::now().format());
        match outcome {
            StepOutcome::Succeeded {
                result,
                produces,
                exit_code,
            } => {
                run.status = StepStatus::Succeeded;
                run.result = Some(result);
                run.produces = produces;
                run.exit_code = exit_code;
            }
            StepOutcome::Skipped { note } => {
                run.status = StepStatus::Skipped;
                run.note = Some(note);
            }
            StepOutcome::Refused { code, note } => {
                // A refusal is a typed failure: the step did not execute because its inputs or the
                // context it needs are absent. The code rides in the step result so the timeline and
                // the receipt carry machine-readable facts, not a prose-only skip.
                run.result = Some(serde_json::json!({
                    "refused": true,
                    "code": code,
                    "note": note,
                }));
                run.note = Some(note.clone());
                if optional {
                    run.status = StepStatus::Skipped;
                } else {
                    run.status = StepStatus::Failed;
                    self.run.status = RunStatus::Failed;
                    self.run.error = Some(format!("step {step_id:?} refused: {code}"));
                    self.run.finished_at = Some(crate::now().format());
                }
            }
            StepOutcome::Failed { note, exit_code } => {
                run.exit_code = exit_code;
                if optional {
                    run.status = StepStatus::Skipped;
                    run.note = Some(format!("optional step failed: {note}"));
                } else {
                    run.status = StepStatus::Failed;
                    run.note = Some(note.clone());
                    self.run.status = RunStatus::Failed;
                    self.run.error = Some(format!("step {step_id:?} failed: {note}"));
                    self.run.finished_at = Some(crate::now().format());
                }
            }
        }
        Ok(())
    }

    /// Finish the run: enforce the wall clock and settle the status.
    pub fn finish(&mut self) -> RunStatus {
        if self.run.status.is_terminal() {
            return self.run.status;
        }
        if let Some(started) = self.run.started_at.as_deref()
            && let Ok(started) = Timestamp::parse(started)
        {
            let elapsed = (crate::now().as_unix_millis() - started.as_unix_millis()).max(0);
            if elapsed > (MAX_RUN_SECONDS as i64) * 1000 {
                self.run.status = RunStatus::Failed;
                self.run.error = Some("the run exceeded its 2 h wall clock".to_string());
                self.run.finished_at = Some(crate::now().format());
                return self.run.status;
            }
        }
        let failed = self.run.steps.iter().any(|step| {
            step.status == StepStatus::Failed || step.status == StepStatus::Interrupted
        });
        let status = if failed {
            RunStatus::Failed
        } else {
            RunStatus::Succeeded
        };
        self.run.status = status;
        self.run.finished_at = Some(crate::now().format());
        status
    }

    /// Mark the run cancelled.
    pub fn cancel(&mut self) {
        if self.run.status.is_terminal() {
            return;
        }
        self.run.status = RunStatus::Cancelled;
        self.run.finished_at = Some(crate::now().format());
        for step in &mut self.run.steps {
            if !step.status.is_terminal() {
                step.status = StepStatus::Cancelled;
            }
        }
    }

    /// Fail the run with a terminal error.
    ///
    /// Used by a driver that reached a terminal "cannot continue" state with no step left to
    /// settle (a recovered run whose gate was already denied/expired). Without it, `finish()`
    /// would recompute success from the step rows and settle a run `succeeded` around a dead gate —
    /// the exact false success the gate design forbids (research R-B3-5).
    pub fn fail(&mut self, error: impl Into<String>) {
        if self.run.status.is_terminal() {
            return;
        }
        self.run.status = RunStatus::Failed;
        self.run.error = Some(error.into());
        self.run.finished_at = Some(crate::now().format());
    }

    /// Take the run record (the driver persists it).
    pub fn into_run(self) -> WorkflowRun {
        self.run
    }
}

// ── receipts ────────────────────────────────────────────────────────────────────────────────

/// One artifact row in a receipt.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReceiptArtifact {
    /// The artifact id.
    pub id: String,
    /// The path (run-relative or confined absolute, as recorded).
    pub path: String,
    /// A label.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// Bytes.
    pub bytes: u64,
    /// SHA-256.
    pub sha256: String,
    /// `run` or `workspace`.
    pub mode: String,
}

/// The engine block.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReceiptEngine {
    /// Engine name.
    pub name: String,
    /// Engine version.
    pub version: String,
    /// Contract revision the run was recorded under.
    pub contract_revision: u32,
}

/// The safety block: a run never shells and never calls a model.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReceiptSafety {
    /// No shell was used.
    pub shell: bool,
    /// argv only.
    pub argv_only: bool,
    /// Model calls made.
    pub model_calls: u32,
}

/// The workflow block.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReceiptWorkflow {
    /// `workflow/2`.
    pub schema: String,
    /// The definition id.
    pub id: String,
    /// The display name.
    pub name: String,
    /// The source label (`bundle`, `data-dir`, `workspace`).
    pub source: String,
    /// The canonical definition hash.
    pub definition_sha256: String,
}

/// The run block.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReceiptRun {
    /// The run id.
    pub id: String,
    /// The root label (`workspace:<id>`), never an absolute path.
    pub root: String,
    /// The status.
    pub status: String,
    /// When created.
    pub created: String,
    /// When started.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started: Option<String>,
    /// When finished.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finished: Option<String>,
    /// Duration in seconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_s: Option<u64>,
    /// The native job id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub job_id: Option<String>,
    /// The run this one resumed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resumed_from: Option<String>,
    /// The resume mode.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resume_mode: Option<String>,
}

/// One gate row in a receipt.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReceiptGate {
    /// The step id.
    pub step: String,
    /// The status.
    pub status: String,
    /// When decided.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decided_at: Option<String>,
    /// The action hash the decision is bound to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action_sha256: Option<String>,
    /// The deny reason.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// `workflow-receipt/1`: the run record. Not a claim/verdict (A6).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkflowReceipt {
    /// Always `workflow-receipt/1`.
    pub schema: String,
    /// The workflow block.
    pub workflow: ReceiptWorkflow,
    /// The run block.
    pub run: ReceiptRun,
    /// The public step rows.
    pub steps: Vec<StepRun>,
    /// The artifacts.
    pub artifacts: Vec<ReceiptArtifact>,
    /// The detected tools.
    #[serde(default)]
    pub tools: Vec<serde_json::Value>,
    /// The exact argv arrays, redacted.
    #[serde(default)]
    pub commands: Vec<Vec<String>>,
    /// The gates.
    #[serde(default)]
    pub gates: Vec<ReceiptGate>,
    /// The engine identity.
    pub engine: ReceiptEngine,
    /// The safety block.
    pub safety: ReceiptSafety,
    /// Author notes.
    #[serde(default)]
    pub notes: Vec<String>,
    /// The terminal error.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// Build a receipt from a run, definition and gates.
#[must_use]
#[allow(clippy::too_many_arguments)]
pub fn build_receipt(
    workflow: &ValidatedWorkflow,
    run: &WorkflowRun,
    gates: &BTreeMap<String, Gate>,
    root_label: &str,
    source: &str,
    artifacts: Vec<ReceiptArtifact>,
    commands: Vec<Vec<String>>,
    engine_version: &str,
) -> WorkflowReceipt {
    let duration_s = run
        .started_at
        .as_deref()
        .and_then(|started| Timestamp::parse(started).ok())
        .map(|started| {
            let finished = run
                .finished_at
                .as_deref()
                .and_then(|finished| Timestamp::parse(finished).ok())
                .unwrap_or_else(crate::now);
            u64::try_from(((finished.as_unix_millis() - started.as_unix_millis()).max(0)) / 1000)
                .unwrap_or(0)
        });
    WorkflowReceipt {
        schema: RECEIPT_SCHEMA.to_string(),
        workflow: ReceiptWorkflow {
            schema: WORKFLOW_SCHEMA.to_string(),
            id: workflow.definition.id.clone(),
            name: workflow.definition.name.clone(),
            source: source.to_string(),
            definition_sha256: workflow.definition_sha256.clone(),
        },
        run: ReceiptRun {
            id: run.id.clone(),
            root: root_label.to_string(),
            status: run.status.as_str().to_string(),
            created: run.created_at.clone(),
            started: run.started_at.clone(),
            finished: run.finished_at.clone(),
            duration_s,
            job_id: run.job_id.clone(),
            resumed_from: run.resumed_from.clone(),
            resume_mode: run.resume_mode.clone(),
        },
        steps: run.steps.clone(),
        artifacts,
        tools: Vec::new(),
        commands,
        gates: gates
            .values()
            .map(|gate| ReceiptGate {
                step: gate.step.clone(),
                status: gate.status.as_str().to_string(),
                decided_at: gate.decided_at.clone(),
                action_sha256: gate.action_sha256.clone(),
                note: gate.note.clone(),
            })
            .collect(),
        engine: ReceiptEngine {
            name: "codedon".to_string(),
            version: engine_version.to_string(),
            contract_revision: 10,
        },
        safety: ReceiptSafety {
            shell: false,
            argv_only: true,
            model_calls: 0,
        },
        notes: workflow.definition.notes.clone(),
        error: run.error.clone(),
    }
}

/// The wall-clock bound for one step.
#[must_use]
pub fn step_timeout(step: &WorkflowStep) -> Duration {
    Duration::from_secs(step.timeout_s.unwrap_or(DEFAULT_STEP_TIMEOUT_S))
}

#[cfg(test)]
mod tests {
    use super::{
        GateStatus, NextAction, RunStatus, StepOutcome, StepStatus, TemplateContext,
        WorkflowMachine, build_receipt, canonical_sha256, load_definition, render_template,
        safe_run_relative,
    };
    use serde_json::json;

    fn definition_text() -> String {
        json!({
            "schema": "workflow/2",
            "id": "map-and-plan",
            "name": "Map and plan",
            "description": "two steps and a gate",
            "inputs": [{"id": "root", "type": "root", "required": true}],
            "steps": [
                {"id": "map", "kind": "command", "needs": [],
                 "command": {"argv": ["cargo", "metadata", "--format-version", "1"]},
                 "produces": [{"id": "map_scan", "path": "map.json"}]},
                {"id": "gate", "kind": "gate", "needs": ["map"],
                 "gate": {"prompt": "Review the map before planning", "ttl_s": 86400}},
                {"id": "summary", "kind": "notify", "needs": ["gate"],
                 "notify": {"render": "plan", "path": "plan.md",
                            "sources": {"map": "{{steps.map.result}}"}}}
            ],
            "outputs": [{"id": "plan_md", "path": "plan.md", "label": "Plan"}],
            "confirm": "map-and-plan",
            "notes": ["a fixture"]
        })
        .to_string()
    }

    #[test]
    fn a_valid_definition_loads_with_a_topological_order() {
        let workflow = load_definition(&definition_text()).expect("valid");
        assert_eq!(workflow.order, vec!["map", "gate", "summary"]);
        assert!(workflow.ancestors["gate"].contains("map"));
        assert!(workflow.ancestors["summary"].contains("gate"));
        assert_eq!(workflow.definition_sha256.len(), 64);
        assert_eq!(
            workflow.definition_sha256,
            canonical_sha256(&workflow.definition)
        );
    }

    #[test]
    fn validation_returns_every_stable_code() {
        let cases: Vec<(serde_json::Value, &str)> = vec![
            (
                json!({"schema": "workflow/2", "id": "x", "name": "x", "inputs": [{"id": "root", "type": "root"}],
                "steps": [
                    {"id": "a", "kind": "command", "command": {"argv": ["x"]}},
                    {"id": "a", "kind": "command", "command": {"argv": ["y"]}}
                ]}),
                "duplicate_id",
            ),
            (
                json!({"schema": "workflow/2", "id": "x", "name": "x", "inputs": [{"id": "root", "type": "root"}],
                "steps": [
                    {"id": "a", "kind": "command", "needs": ["b"], "command": {"argv": ["x"]}},
                    {"id": "b", "kind": "command", "needs": ["a"], "command": {"argv": ["x"]}}
                ]}),
                "needs_cycle",
            ),
            (
                json!({"schema": "workflow/2", "id": "x", "name": "x", "inputs": [{"id": "root", "type": "root"}],
                       "steps": [{"id": "a", "kind": "command", "needs": ["missing"], "command": {"argv": ["x"]}}]}),
                "missing_needs",
            ),
            (
                json!({"schema": "workflow/2", "id": "x", "name": "x", "inputs": [{"id": "root", "type": "root"}],
                       "steps": [{"id": "a", "kind": "command", "command": {"argv": ["sh", "-c", "rm -rf /"]}}]}),
                "bad_argv",
            ),
            (
                json!({"schema": "workflow/2", "id": "x", "name": "x", "inputs": [{"id": "root", "type": "root"}],
                       "steps": [{"id": "a", "kind": "notify", "notify": {"render": "plan", "path": "../escape.md"}}]}),
                "unsafe_path",
            ),
            (
                json!({"schema": "workflow/2", "id": "x", "name": "x", "inputs": [{"id": "root", "type": "root"}],
                       "steps": [{"id": "a", "kind": "command", "command": {"argv": ["x"]}, "timeout_s": 9000}]}),
                "bad_timeout",
            ),
            (
                json!({"schema": "workflow/2", "id": "x", "name": "x", "inputs": [{"id": "root", "type": "root"}],
                       "steps": [{"id": "a", "kind": "route", "route": {"id": "workspace.explode"}}]}),
                "unknown_route",
            ),
            (
                json!({"schema": "workflow/2", "id": "x", "name": "x", "inputs": [{"id": "root", "type": "root"}],
                       "steps": [{"id": "a", "kind": "route",
                                  "route": {"id": "receipt.seal", "args": {"cliam": "{{root}}"}}}]}),
                "unknown_route_argument",
            ),
            (
                json!({"schema": "workflow/3", "id": "x", "name": "x", "inputs": [{"id": "root", "type": "root"}],
                       "steps": [{"id": "a", "kind": "command", "command": {"argv": ["x"]}}]}),
                "bad_schema",
            ),
            (
                json!({"schema": "workflow/2", "id": "x", "name": "x", "inputs": [],
                       "steps": [{"id": "a", "kind": "command", "command": {"argv": ["x"]}}]}),
                "missing_root_input",
            ),
            (
                json!({"schema": "workflow/2", "id": "x", "name": "x", "inputs": [{"id": "root", "type": "root"}],
                       "steps": [{"id": "a", "kind": "command", "command": {"argv": ["x"]}},
                                 {"id": "b", "kind": "notify", "needs": ["a"], "notify": {"render": "plan", "path": "{{steps.c.result}}"},
                                  "args": {"x": "{{steps.b.result}}"}}]}),
                "forward_reference",
            ),
        ];
        for (case, code) in cases {
            let errors = load_definition(&case.to_string()).expect_err("must fail");
            assert!(
                errors.iter().any(|error| error.code == code),
                "expected {code}, got {errors:?}"
            );
        }
    }

    #[test]
    fn templates_keep_native_types_and_read_only_ancestors() {
        let mut context = TemplateContext {
            root: json!("workspace:test"),
            ..TemplateContext::default()
        };
        context.steps.insert(
            "map".to_string(),
            json!({"status": "succeeded", "result": {"scan_file": "map.json"}, "produces": {}}),
        );
        assert_eq!(
            render_template("{{root}}", &context).expect("render"),
            json!("workspace:test")
        );
        assert_eq!(
            render_template("file: {{steps.map.result.scan_file}}", &context).expect("render"),
            json!("file: map.json")
        );
        assert_eq!(
            render_template("{{steps.map.result}}", &context).expect("render"),
            json!({"scan_file": "map.json"})
        );
        assert!(render_template("{{inputs.missing}}", &context).is_err());
    }

    #[test]
    fn the_run_machine_success_failure_optional_gate_and_receipt() {
        let workflow = load_definition(&definition_text()).expect("valid");
        let mut machine = WorkflowMachine::start(
            workflow.clone(),
            json!({"root": "workspace:test", "workspace": "workspace:test"}),
            "/data/workflows/run-1".to_string(),
        )
        .expect("start");
        // map
        let NextAction::Execute { step, .. } = machine.next() else {
            panic!("expected map");
        };
        assert_eq!(step, "map");
        machine.begin_step("map").expect("begin");
        machine
            .complete_step(
                "map",
                StepOutcome::Succeeded {
                    result: json!({"scan_file": "map.json"}),
                    produces: vec!["/data/workflows/run-1/map.json".to_string()],
                    exit_code: Some(0),
                },
            )
            .expect("complete");
        // gate
        let NextAction::AwaitGate { gate, .. } = machine.next() else {
            panic!("expected gate");
        };
        let gate = machine.open_gate(gate);
        assert_eq!(gate.status, GateStatus::Pending);
        assert_eq!(machine.run().status, RunStatus::AwaitingGate);
        let approved = machine.decide_gate(&gate.id, true, None).expect("approve");
        assert_eq!(approved.status, GateStatus::Approved);
        assert!(approved.action_sha256.is_some());
        // The approved gate executes as a no-op success, then the summary runs.
        let NextAction::Execute { step, .. } = machine.next() else {
            panic!("expected the approved gate step");
        };
        assert_eq!(step, "gate");
        machine.begin_step("gate").expect("begin gate");
        machine
            .complete_step(
                "gate",
                StepOutcome::Succeeded {
                    result: json!({"approved": true}),
                    produces: Vec::new(),
                    exit_code: None,
                },
            )
            .expect("complete gate");
        // summary (notify)
        let NextAction::Execute { step, .. } = machine.next() else {
            panic!("expected summary");
        };
        assert_eq!(step, "summary");
        machine.begin_step("summary").expect("begin");
        machine
            .complete_step(
                "summary",
                StepOutcome::Succeeded {
                    result: json!({"path": "plan.md"}),
                    produces: vec!["/data/workflows/run-1/plan.md".to_string()],
                    exit_code: None,
                },
            )
            .expect("complete");
        assert_eq!(machine.finish(), RunStatus::Succeeded);
        let run = machine.into_run();
        let receipt = build_receipt(
            &workflow,
            &run,
            &std::collections::BTreeMap::new(),
            "workspace:test",
            "data-dir",
            Vec::new(),
            vec![vec!["cargo".to_string(), "metadata".to_string()]],
            "0.1.0",
        );
        assert_eq!(receipt.schema, "workflow-receipt/1");
        assert!(!receipt.safety.shell);
        assert!(receipt.safety.argv_only);
        assert_eq!(receipt.safety.model_calls, 0);
        assert_eq!(receipt.engine.contract_revision, 10);
        assert_eq!(receipt.run.status, "succeeded");
    }

    #[test]
    fn a_failed_required_step_stops_the_run_and_an_optional_one_skips() {
        let mut value: serde_json::Value = serde_json::from_str(&definition_text()).expect("json");
        value["steps"][0]["optional"] = json!(true);
        for step in value["steps"].as_array_mut().expect("steps") {
            if step["id"] == "summary" {
                step["kind"] = json!("command");
                step["optional"] = json!(false);
                step["command"] = json!({"argv": ["cargo", "check"]});
                step.as_object_mut().expect("object").remove("notify");
            }
            if step["id"] == "gate" {
                step["kind"] = json!("command");
                step["command"] = json!({"argv": ["cargo", "check"]});
                step.as_object_mut().expect("object").remove("gate");
            }
        }
        let workflow = load_definition(&value.to_string()).expect("valid");
        let mut machine = WorkflowMachine::start(
            workflow,
            json!({"root": "workspace:test"}),
            "/run".to_string(),
        )
        .expect("start");
        let NextAction::Execute { step, .. } = machine.next() else {
            panic!("step");
        };
        machine.begin_step(&step).expect("begin");
        machine
            .complete_step(
                &step,
                StepOutcome::Failed {
                    note: "tool missing".to_string(),
                    exit_code: None,
                },
            )
            .expect("complete");
        assert_eq!(
            machine.run().step(&step).expect("step").status,
            StepStatus::Skipped,
            "optional failures skip"
        );
        let NextAction::Execute { step, .. } = machine.next() else {
            panic!("next step");
        };
        machine.begin_step(&step).expect("begin");
        machine
            .complete_step(
                &step,
                StepOutcome::Failed {
                    note: "boom".to_string(),
                    exit_code: Some(1),
                },
            )
            .expect("complete");
        assert_eq!(machine.finish(), RunStatus::Failed);
        assert!(machine.run().error.is_some());
    }

    #[test]
    fn a_deny_needs_a_note_and_binding_is_checked() {
        let workflow = load_definition(&definition_text()).expect("valid");
        let mut machine = WorkflowMachine::start(
            workflow,
            json!({"root": "workspace:test"}),
            "/run".to_string(),
        )
        .expect("start");
        let NextAction::Execute { step, .. } = machine.next() else {
            panic!("map");
        };
        machine.begin_step(&step).expect("begin");
        machine
            .complete_step(
                &step,
                StepOutcome::Succeeded {
                    result: json!({}),
                    produces: Vec::new(),
                    exit_code: Some(0),
                },
            )
            .expect("complete");
        let NextAction::AwaitGate { gate, .. } = machine.next() else {
            panic!("gate");
        };
        let gate = machine.open_gate(gate);
        assert!(machine.decide_gate(&gate.id, false, None).is_err());
        let denied = machine
            .decide_gate(&gate.id, false, Some("not yet"))
            .expect("deny");
        assert_eq!(denied.status, GateStatus::Denied);
        assert!(matches!(
            machine.next(),
            NextAction::Done {
                status: RunStatus::Failed
            }
        ));
    }

    #[test]
    fn resume_refuses_a_side_effecting_step_unless_marked_safe() {
        let workflow = load_definition(&definition_text()).expect("valid");
        let machine = WorkflowMachine::start(
            workflow.clone(),
            json!({"root": "workspace:test"}),
            "/run".to_string(),
        )
        .expect("start");
        let _ = machine.next();
        let mut run = machine.into_run();
        run.status = RunStatus::Interrupted;
        run.steps[0].status = StepStatus::Interrupted;
        let error = WorkflowMachine::resume_from(workflow.clone(), run.clone(), Vec::new())
            .expect_err("unsafe");
        assert!(matches!(
            error,
            super::MachineError::ResumeUnsafe { unsafe_steps } if unsafe_steps[0].id == "map"
        ));
        // A definition whose steps are all `resume:"safe"` resumes the same shape of run — but its
        // hash differs, so a run recorded against the old definition is refused by the binding.
        let mut value: serde_json::Value = serde_json::from_str(&definition_text()).expect("json");
        for step in value["steps"].as_array_mut().expect("steps") {
            step["resume"] = json!("safe");
        }
        let safe = load_definition(&value.to_string()).expect("valid safe");
        assert_ne!(safe.definition_sha256, workflow.definition_sha256);
        assert!(
            WorkflowMachine::resume_from(safe.clone(), run.clone(), Vec::new()).is_err(),
            "a changed definition cannot resume an old run"
        );
        // A run recorded against the safe definition resumes from the interrupted step.
        let machine = WorkflowMachine::start(
            safe.clone(),
            json!({"root": "workspace:test"}),
            "/run".to_string(),
        )
        .expect("start");
        let _ = machine.next();
        let mut run = machine.into_run();
        run.status = RunStatus::Interrupted;
        run.steps[0].status = StepStatus::Interrupted;
        let resumed =
            WorkflowMachine::resume_from(safe, run, Vec::new()).expect("safe resume is allowed");
        assert_eq!(resumed.run().status, RunStatus::Running);
        assert!(matches!(
            resumed.next(),
            NextAction::Execute { step, .. } if step == "map"
        ));
    }

    #[test]
    fn a_refusal_is_a_typed_failed_step_with_a_recorded_code() {
        let definition = json!({
            "schema": "workflow/2",
            "id": "refuse",
            "name": "Refuse",
            "inputs": [{"id": "root", "type": "root", "required": true}],
            "steps": [
                {"id": "seal", "kind": "route", "route": {"id": "receipt.seal"}},
                {"id": "after", "kind": "route", "needs": ["seal"], "route": {"id": "workspace.reindex"}}
            ]
        });
        let workflow = load_definition(&definition.to_string()).expect("valid refusal definition");
        let mut machine = WorkflowMachine::start(
            workflow.clone(),
            json!({"root": "workspace:test"}),
            "/run".to_string(),
        )
        .expect("start");
        let NextAction::Execute { step, .. } = machine.next() else {
            panic!("seal");
        };
        machine.begin_step(&step).expect("begin");
        machine
            .complete_step(
                &step,
                StepOutcome::Refused {
                    code: "receipt_inputs_missing".to_string(),
                    note: "the run has no receipt inputs".to_string(),
                },
            )
            .expect("complete");
        let row = machine.run().step("seal").expect("seal row");
        assert_eq!(row.status, StepStatus::Failed);
        assert_eq!(
            row.result.as_ref().expect("result")["code"].as_str(),
            Some("receipt_inputs_missing")
        );
        assert_eq!(
            row.result.as_ref().expect("result")["refused"].as_bool(),
            Some(true)
        );
        assert!(
            machine
                .run()
                .error
                .as_deref()
                .is_some_and(|error| error.contains("receipt_inputs_missing"))
        );
        assert_eq!(machine.finish(), RunStatus::Failed);

        // An optional refusal skips the step but keeps the typed code visible in the result.
        let mut value: serde_json::Value =
            serde_json::from_str(&definition.to_string()).expect("json");
        value["steps"][0]["optional"] = json!(true);
        let workflow = load_definition(&value.to_string()).expect("valid optional definition");
        let mut machine = WorkflowMachine::start(
            workflow,
            json!({"root": "workspace:test"}),
            "/run".to_string(),
        )
        .expect("start");
        let NextAction::Execute { step, .. } = machine.next() else {
            panic!("seal");
        };
        machine.begin_step(&step).expect("begin");
        machine
            .complete_step(
                &step,
                StepOutcome::Refused {
                    code: "library_not_configured".to_string(),
                    note: "no library root".to_string(),
                },
            )
            .expect("complete");
        let row = machine.run().step("seal").expect("seal row");
        assert_eq!(row.status, StepStatus::Skipped);
        assert_eq!(
            row.result.as_ref().expect("result")["code"].as_str(),
            Some("library_not_configured")
        );
        assert_eq!(machine.finish(), RunStatus::Succeeded);
    }

    #[test]
    fn fail_settles_a_run_no_step_can() {
        let workflow = load_definition(&definition_text()).expect("valid");
        let mut machine = WorkflowMachine::start(
            workflow,
            json!({"root": "workspace:test"}),
            "/run".to_string(),
        )
        .expect("start");
        machine.fail("the gate was already dead");
        assert_eq!(machine.run().status, RunStatus::Failed);
        assert_eq!(
            machine.run().error.as_deref(),
            Some("the gate was already dead")
        );
        // A settled run is never rewritten.
        machine.fail("a second failure");
        assert_eq!(
            machine.run().error.as_deref(),
            Some("the gate was already dead")
        );
        assert_eq!(machine.finish(), RunStatus::Failed);
    }

    #[test]
    fn safe_paths_and_kinds() {
        assert!(safe_run_relative("plan.md"));
        assert!(safe_run_relative("docs/plan.md"));
        assert!(!safe_run_relative("/abs.md"));
        assert!(!safe_run_relative("../up.md"));
        assert!(!safe_run_relative(".git/config"));
        assert!(!safe_run_relative(".codedon/x"));
    }
}
