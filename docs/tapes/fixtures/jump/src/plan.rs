//! What a release would do, before it does it.

/// A package to publish, and the version it gets.
pub struct Step {
    pub package: String,
    pub version: String,
}

/// The steps of a release, in order.
pub struct Plan {
    pub steps: Vec<Step>,
}

/// The plan as lines to print.
pub fn describe(plan: &Plan) -> Vec<String> {
    let line = |step: &Step| format!("publish {} {}", step.package, step.version);
    plan.steps.iter().map(line).collect()
}
