//! `Send`, `Sync` and `'static` of the contract's types, asserted at compile
//! time (#950, item 12). Losing one on a type listed here is a breaking
//! change, so it fails this test's build rather than passing unnoticed.
//!
//! The traits' own bounds are their supertraits: `Plugin`, `SourceRenderer`,
//! `TextTransform`, `CustomAction`, `RenderEnvironment` and (since #952,
//! uniform with rs-rich's `Renderable`) `PluginComponent` are `Send + Sync`;
//! `PluginRegistrar` has neither (lent as `&mut dyn`). The `#[repr(C)]` ABI
//! structs that carry raw pointers (`AbiStr`, `AbiCapabilityEntry`,
//! `AbiOutput`, `PluginDescriptor`) are neither, as raw pointers are not.

#![allow(dead_code)]

use rich_plugin_api::abi::{
    AbiCapability, AbiError, CapabilityKind, Exports, PluginAbi, PluginFunctions, PluginVTable,
};
use rich_plugin_api::component::{
    ComponentBinding, ComponentContext, ComponentEvent, ComponentFactory, ComponentFlow,
    ComponentView, PluginComponent,
};
use rich_plugin_api::environment::{RenderEnvironment, Support, TargetCapabilities};
use rich_plugin_api::{
    Capability, CustomAction, HighlighterFactory, LinkedPlugin, Plugin, PluginError,
    PluginMetadata, SourceRenderer, TextTransform,
};

const fn send<T: Send + ?Sized>() {}
const fn send_sync<T: Send + Sync + ?Sized>() {}
const fn send_sync_static<T: Send + Sync + 'static>() {}

// Send + Sync: the values a host keeps, shares and reports.
const _: () = {
    send_sync::<PluginMetadata>();
    send_sync::<Capability>();
    send_sync::<PluginError>();
    send_sync::<LinkedPlugin>();
    send_sync::<HighlighterFactory>();
    send_sync::<ComponentFactory>();
    send_sync::<ComponentEvent>();
    send_sync::<ComponentFlow>();
    send_sync::<ComponentView>();
    send_sync::<ComponentBinding>();
    send_sync::<ComponentContext<'static>>();
    send_sync::<TargetCapabilities>();
    send_sync::<Support>();
    send_sync::<AbiError>();
    send_sync::<AbiCapability>();
    send_sync::<CapabilityKind>();
    send_sync::<PluginAbi>();
    send_sync::<Exports>();
    send_sync::<PluginVTable>();
    send_sync::<PluginFunctions>();
};

// The trait objects a host holds.
const _: () = {
    send_sync::<dyn Plugin>();
    send_sync::<dyn SourceRenderer>();
    send_sync::<dyn TextTransform>();
    send_sync::<dyn CustomAction>();
    send_sync::<dyn RenderEnvironment>();
    send_sync::<dyn PluginComponent>();
    send_sync::<dyn rich::Highlighter>();
    send_sync::<dyn rich::Renderable>();
};

// The errors fit `Box<dyn Error + Send + Sync>` (and so `anyhow` and `?`).
const _: () = {
    send_sync_static::<PluginError>();
    send_sync_static::<AbiError>();
};

#[test]
fn errors_box_as_dyn_error() {
    let boxed: Box<dyn std::error::Error + Send + Sync> = Box::new(PluginError::other("x"));
    assert_eq!(boxed.to_string(), "x");
    let boxed: Box<dyn std::error::Error + Send + Sync> = Box::new(AbiError::Invalid("y".into()));
    assert_eq!(boxed.to_string(), "y");
}
