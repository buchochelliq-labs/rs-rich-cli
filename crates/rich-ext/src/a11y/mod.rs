//! Accessibility: semantic text for screen readers ([`semantic_text`],
//! [`AccessibleText`]), user presentation preferences
//! ([`AccessibilityPolicy`]) and colour checks ([`contrast`]).

pub mod contrast;
mod policy;
mod semantic;

pub use policy::{AccessibilityPolicy, Status, SymbolSet};
pub use semantic::{AccessibleText, semantic_text};
