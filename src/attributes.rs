//! Declaration attributes (`@name`) and conditional compilation (`@cfg`).
//!
//! This module is the single source of truth for the attribute surface. The
//! parser stores attributes as generic [`Attribute`] values; everything that
//! needs to interpret them goes through the registry and the lowering helpers
//! here so that string names do not leak across the compiler.
//!
//! Attributes are *metadata*, not structural layout. Structural properties
//! such as alignment and packing stay in `with { ... }`; `@packed` is accepted
//! as a declarative alias for the shape layout flag because it changes ABI.

use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, OnceLock};

use crate::ast::*;
use crate::diagnostic::Diagnostic;

/// The declaration kinds an attribute may target.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum AttrTarget {
    Flow,
    ExternFlow,
    Shape,
    Mark,
    Choice,
    Opaque,
    Global,
}

impl AttrTarget {
    pub fn label(self) -> &'static str {
        match self {
            Self::Flow => "flow",
            Self::ExternFlow => "extern flow",
            Self::Shape => "shape",
            Self::Mark => "mark",
            Self::Choice => "choice",
            Self::Opaque => "opaque",
            Self::Global => "global",
        }
    }
}

/// Inline hint carried to the backends.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum InlineKind {
    None,
    Inline,
    NoInline,
}

/// A calling convention accepted by `@calling_convention`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Cc {
    /// The platform default C convention (`ccc` in LLVM).
    C,
    /// The host system convention; identical to `C` on the supported targets.
    System,
    /// 32-bit x86 Windows stdcall.
    Stdcall,
}

impl Cc {
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "C" | "c" | "default" => Some(Self::C),
            "system" | "System" => Some(Self::System),
            "stdcall" | "Stdcall" => Some(Self::Stdcall),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::C => "C",
            Self::System => "system",
            Self::Stdcall => "stdcall",
        }
    }
}

/// Application kind selected by `@entry`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum EntryKind {
    Console,
    WindowsGui,
}

impl EntryKind {
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "console" => Some(Self::Console),
            "windows_gui" => Some(Self::WindowsGui),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Console => "console",
            Self::WindowsGui => "windows_gui",
        }
    }
}

/// Canonical target description used by `@cfg`, backends and the build cache.
///
/// This is the single representation for target facts (the old `CfgSet` target
/// fields, `llvm::LlvmTarget` and `abi::Arch` were partial views). `CfgSet`
/// keeps the enabled feature set on top of it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    /// Canonical OS name (`linux`, `windows`, `macos`, `wasi`, ...).
    pub os: String,
    /// Canonical arch name (`x86_64`, `aarch64`, `wasm32`, ...).
    pub arch: String,
    /// Target environment/ABI flavor (`gnu`, `msvc`, `musl`, ``, ...).
    pub target_env: String,
    /// Pointer width in bits (64 for the supported native targets, 32 for wasm32).
    pub pointer_width: u32,
    /// LLVM/target triple when known (empty for the plain host default).
    pub triple: String,
}

impl Target {
    pub fn host() -> Self {
        let os = std::env::consts::OS.to_string();
        let arch = normalize_arch(std::env::consts::ARCH);
        let target_env = default_target_env(&os);
        let pointer_width = if cfg!(target_pointer_width = "32") {
            32
        } else {
            64
        };
        Self {
            os,
            arch,
            target_env,
            pointer_width,
            triple: String::new(),
        }
    }

    /// Parse a `--target` value. Accepts known triples and the legacy wasm32
    /// spellings. Returns `None` for unknown targets.
    pub fn parse(text: &str) -> Option<Self> {
        let t = text.trim();
        match t {
            "wasm32-wasi" | "wasm32" | "wasi" => Some(Self {
                os: "wasi".to_string(),
                arch: "wasm32".to_string(),
                target_env: "p1".to_string(),
                pointer_width: 32,
                triple: "wasm32-unknown-wasi".to_string(),
            }),
            "x86_64-pc-windows-msvc" | "x86_64-windows-msvc" => Some(Self {
                os: "windows".to_string(),
                arch: "x86_64".to_string(),
                target_env: "msvc".to_string(),
                pointer_width: 64,
                triple: "x86_64-pc-windows-msvc".to_string(),
            }),
            "x86_64-pc-windows-gnu" | "x86_64-windows-gnu" => Some(Self {
                os: "windows".to_string(),
                arch: "x86_64".to_string(),
                target_env: "gnu".to_string(),
                pointer_width: 64,
                triple: "x86_64-pc-windows-gnu".to_string(),
            }),
            "x86_64-unknown-linux-gnu" | "x86_64-linux-gnu" => Some(Self {
                os: "linux".to_string(),
                arch: "x86_64".to_string(),
                target_env: "gnu".to_string(),
                pointer_width: 64,
                triple: "x86_64-unknown-linux-gnu".to_string(),
            }),
            "aarch64-unknown-linux-gnu" | "aarch64-linux-gnu" => Some(Self {
                os: "linux".to_string(),
                arch: "aarch64".to_string(),
                target_env: "gnu".to_string(),
                pointer_width: 64,
                triple: "aarch64-unknown-linux-gnu".to_string(),
            }),
            "aarch64-apple-darwin" => Some(Self {
                os: "macos".to_string(),
                arch: "aarch64".to_string(),
                target_env: "".to_string(),
                pointer_width: 64,
                triple: "aarch64-apple-darwin".to_string(),
            }),
            "x86_64-apple-darwin" => Some(Self {
                os: "macos".to_string(),
                arch: "x86_64".to_string(),
                target_env: "".to_string(),
                pointer_width: 64,
                triple: "x86_64-apple-darwin".to_string(),
            }),
            _ => None,
        }
    }

    pub fn is_wasm32(&self) -> bool {
        self.arch == "wasm32"
    }

    /// The native C ABI family for by-value records, when one is known.
    pub fn abi_arch(&self) -> Option<crate::abi::Arch> {
        match self.arch.as_str() {
            "x86_64" if self.os == "windows" => Some(crate::abi::Arch::X86_64Windows),
            "x86_64" => Some(crate::abi::Arch::X86_64),
            "aarch64" => Some(crate::abi::Arch::Aarch64),
            _ => None,
        }
    }

    pub fn llvm_triple(&self) -> Option<&str> {
        if self.triple.is_empty() {
            None
        } else {
            Some(self.triple.as_str())
        }
    }

    pub fn llvm_datalayout(&self) -> Option<&'static str> {
        if self.is_wasm32() {
            Some("e-m:e-p:32:32-p10:8:8-p20:8:8-i64:64-i128:128-n32:64-S128-ni:1:10:20")
        } else {
            None
        }
    }
}

/// The target facts plus enabled features that `@cfg` conditions are evaluated against.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CfgSet {
    pub target: Target,
    pub features: HashSet<String>,
}

impl CfgSet {
    /// The host target with no optional features enabled.
    pub fn host() -> Self {
        Self {
            target: Target::host(),
            features: HashSet::new(),
        }
    }

    pub fn for_target(target: Target) -> Self {
        Self {
            target,
            features: HashSet::new(),
        }
    }

    pub fn with_feature(mut self, feature: impl Into<String>) -> Self {
        self.features.insert(feature.into());
        self
    }

    /// Add every feature from an iterator of names.
    pub fn with_features<I, S>(mut self, features: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.features.extend(features.into_iter().map(Into::into));
        self
    }

    pub fn has_feature(&self, feature: &str) -> bool {
        self.features.contains(feature)
    }

    // Convenience accessors kept for existing call sites.
    pub fn os(&self) -> &str {
        &self.target.os
    }
    pub fn arch(&self) -> &str {
        &self.target.arch
    }
    pub fn target_env(&self) -> &str {
        &self.target.target_env
    }
}

/// The `@cfg` set for this compiler process.
///
/// One process compiles for one target with one feature set, so the driver
/// installs it once before the checker or a backend runs. Library callers that
/// never install one see the plain host target with no features.

static ACTIVE_CFG: OnceLock<CfgSet> = OnceLock::new();
static TEST_CFG_OVERRIDE: Mutex<Option<CfgSet>> = Mutex::new(None);

/// Install the `@cfg` set for this process. Later calls are ignored.
pub fn install_cfg(cfg: CfgSet) {
    let _ = ACTIVE_CFG.set(cfg);
}

/// The installed `@cfg` set, or the host default when none was installed.
pub fn active_cfg() -> &'static CfgSet {
    // Check for test override first
    if let Ok(guard) = TEST_CFG_OVERRIDE.lock() {
        if let Some(ref cfg) = *guard {
            // Leak the CfgSet to get a 'static reference (test-only)
            return Box::leak(Box::new(cfg.clone()));
        }
    }
    ACTIVE_CFG.get_or_init(CfgSet::host)
}

/// Test-only: set a temporary cfg override for the current thread.
/// Only use in tests.
pub fn set_active_cfg_for_test(cfg: CfgSet) {
    if let Ok(mut guard) = TEST_CFG_OVERRIDE.lock() {
        *guard = Some(cfg);
    }
}

/// Test-only: clear the test override.
/// Only use in tests.
pub fn clear_active_cfg_for_test() {
    if let Ok(mut guard) = TEST_CFG_OVERRIDE.lock() {
        *guard = None;
    }
}

fn normalize_arch(arch: &str) -> String {
    match arch {
        "x86-64" | "x86_64" | "amd64" => "x86_64".to_string(),
        "aarch64" | "arm64" => "aarch64".to_string(),
        "wasm32" | "wasm32-wasi" | "wasm32-wasi-p1" | "wasm32-wasi-p2" => "wasm32".to_string(),
        other => other.to_string(),
    }
}

fn normalize_os(os: &str) -> String {
    match os {
        "darwin" => "macos".to_string(),
        other => other.to_string(),
    }
}

fn default_target_env(os: &str) -> String {
    match os {
        "windows" => "msvc".to_string(),
        "linux" => "gnu".to_string(),
        "macos" => "".to_string(),
        "wasi" => "p1".to_string(),
        _ => String::new(),
    }
}

/// A validation problem found on one attribute.
pub struct AttrIssue {
    pub span: Span,
    pub message: String,
    pub help: Option<String>,
}

impl AttrIssue {
    fn new(span: Span, message: impl Into<String>) -> Self {
        Self {
            span,
            message: message.into(),
            help: None,
        }
    }

    fn with_help(span: Span, message: impl Into<String>, help: impl Into<String>) -> Self {
        Self {
            span,
            message: message.into(),
            help: Some(help.into()),
        }
    }

    pub fn into_diagnostic(self) -> Diagnostic {
        let diagnostic = Diagnostic::error(self.message, self.span);
        match self.help {
            Some(help) => diagnostic.with_help(help),
            None => diagnostic,
        }
    }
}

/// Every attribute name the compiler understands, in documentation order.
pub const ATTRIBUTE_NAMES: &[&str] = &[
    "inline",
    "noinline",
    "cold",
    "deprecated",
    "nodiscard",
    "export_name",
    "calling_convention",
    "entry",
    "cfg",
    "packed",
];

/// Names of the positional/named argument keys `@cfg` accepts.
pub const CFG_KEYS: &[&str] = &["os", "arch", "feature", "target_env"];

fn targets_for(name: &str) -> &'static [AttrTarget] {
    use AttrTarget::*;
    match name {
        "inline" | "noinline" | "cold" => &[Flow],
        "nodiscard" => &[Flow, ExternFlow],
        "export_name" => &[Flow],
        "calling_convention" => &[Flow, ExternFlow],
        "entry" => &[Flow],
        "packed" => &[Shape],
        "deprecated" => &[Flow, ExternFlow, Shape, Mark, Choice, Opaque, Global],
        "cfg" => &[Flow, ExternFlow, Shape, Mark, Choice, Opaque, Global],
        _ => &[],
    }
}

/// Whether `name` is a known attribute.
pub fn is_known(name: &str) -> bool {
    ATTRIBUTE_NAMES.contains(&name)
}

/// Validate the attribute list of a declaration.
pub fn validate(attrs: &[Attribute], target: AttrTarget) -> Vec<AttrIssue> {
    let mut issues = Vec::new();
    let mut seen: HashMap<&str, &Attribute> = HashMap::new();
    let mut has_inline = false;
    let mut has_noinline = false;

    for attr in attrs {
        if !is_known(&attr.name) {
            issues.push(AttrIssue::with_help(
                attr.span,
                format!("unknown attribute '@{}' on {}", attr.name, target.label()),
                format!("known attributes: {}", ATTRIBUTE_NAMES.join(", ")),
            ));
            continue;
        }
        if let Some(previous) = seen.insert(attr.name.as_str(), attr) {
            issues.push(AttrIssue::with_help(
                attr.span,
                format!("duplicate attribute '@{}'", attr.name),
                format!(
                    "the first '@{}' is on line {}",
                    previous.name, previous.span.line
                ),
            ));
            continue;
        }
        if !targets_for(&attr.name).contains(&target) {
            let allowed: Vec<_> = targets_for(&attr.name).iter().map(|t| t.label()).collect();
            issues.push(AttrIssue::with_help(
                attr.span,
                format!("'@{}' cannot be applied to {}", attr.name, target.label()),
                format!("it applies to: {}", allowed.join(", ")),
            ));
            continue;
        }
        match attr.name.as_str() {
            "inline" => {
                has_inline = true;
                no_args(attr, &mut issues);
            }
            "noinline" => {
                has_noinline = true;
                no_args(attr, &mut issues);
            }
            "cold" => no_args(attr, &mut issues),
            "deprecated" => {
                if attr.args.len() > 1 {
                    issues.push(AttrIssue::new(
                        attr.span,
                        "'@deprecated' takes at most one message string",
                    ));
                } else if let Some(arg) = attr.args.first() {
                    if arg.key.is_some() || !matches!(arg.value, AttributeValue::String(_)) {
                        issues.push(AttrIssue::new(
                            arg.span,
                            "'@deprecated' expects a string message",
                        ));
                    }
                }
            }
            "nodiscard" => no_args(attr, &mut issues),
            "export_name" => match single_string(attr) {
                Some(name) if is_c_identifier(&name) => {}
                Some(_) => issues.push(AttrIssue::new(
                    attr.span,
                    "'@export_name' must be a valid C identifier",
                )),
                None => issues.push(AttrIssue::new(
                    attr.span,
                    "'@export_name' expects exactly one string",
                )),
            },
            "calling_convention" => match single_string(attr) {
                Some(name) => {
                    match Cc::parse(&name) {
                        None => issues.push(AttrIssue::with_help(
                            attr.span,
                            format!("unknown calling convention \"{name}\""),
                            "valid conventions: \"C\", \"system\", \"stdcall\"",
                        )),
                        Some(Cc::Stdcall) => {
                            // stdcall is a Win32 x86 API convention. On x86_64
                            // Windows the ABI is identical to the default C
                            // convention, so we accept it as a no-op to make Win32
                            // bindings portable. On real 32-bit x86 Windows targets
                            // it is meaningful. Other targets reject it.
                            let t = active_cfg().target.clone();
                            let supported = matches!(t.arch.as_str(), "x86" | "i686" | "i386")
                                || (t.os == "windows" && t.arch == "x86_64");
                            if !supported {
                                issues.push(AttrIssue::with_help(
                                    attr.span,
                                    format!("'@calling_convention(\"stdcall\")' is not supported on target '{}'", if t.triple.is_empty() { t.arch.clone() } else { t.triple.clone() }),
                                    "use \"C\" or \"system\"; stdcall is only valid on Windows x86/x86_64 targets",
                                ));
                            }
                        }
                        Some(_) => {}
                    }
                }
                None => issues.push(AttrIssue::new(
                    attr.span,
                    "'@calling_convention' expects exactly one string",
                )),
            },
            "entry" => {
                let kind = attr.positional().and_then(|value| match value {
                    AttributeValue::String(text) | AttributeValue::Identifier(text) => {
                        EntryKind::parse(text)
                    }
                    _ => None,
                });
                if kind.is_none() {
                    issues.push(AttrIssue::with_help(
                        attr.span,
                        "'@entry' expects 'console' or 'windows_gui'",
                        "write @entry(console) or @entry(windows_gui)",
                    ));
                }
                if attr.args.len() != 1 {
                    issues.push(AttrIssue::new(
                        attr.span,
                        "'@entry' takes exactly one argument",
                    ));
                }
                if kind == Some(EntryKind::WindowsGui) {
                    issues.push(AttrIssue::with_help(
                        attr.span,
                        "'@entry(windows_gui)' is not implemented yet",
                        "use '@entry(console)' on 'main'; the Windows GUI subsystem is not emitted yet",
                    ));
                }
            }
            "cfg" => validate_cfg(attr, &mut issues),
            "packed" => no_args(attr, &mut issues),
            _ => {}
        }
    }

    if has_inline && has_noinline {
        if let Some(attr) = seen.get("noinline") {
            issues.push(AttrIssue::new(
                attr.span,
                "'@inline' and '@noinline' cannot be combined",
            ));
        }
    }

    issues
}

fn no_args(attr: &Attribute, issues: &mut Vec<AttrIssue>) {
    if !attr.args.is_empty() {
        issues.push(AttrIssue::new(
            attr.span,
            format!("'@{}' takes no arguments", attr.name),
        ));
    }
}

fn single_string(attr: &Attribute) -> Option<String> {
    if attr.args.len() != 1 {
        return None;
    }
    let arg = &attr.args[0];
    if arg.key.is_some() {
        return None;
    }
    match &arg.value {
        AttributeValue::String(text) => Some(text.clone()),
        _ => None,
    }
}

fn validate_cfg(attr: &Attribute, issues: &mut Vec<AttrIssue>) {
    if attr.args.is_empty() {
        issues.push(AttrIssue::new(
            attr.span,
            "'@cfg' needs at least one condition",
        ));
        return;
    }
    for arg in &attr.args {
        let Some(key) = arg.key.as_deref() else {
            issues.push(AttrIssue::new(
                arg.span,
                "'@cfg' conditions must be named, e.g. os = \"linux\"",
            ));
            continue;
        };
        if !CFG_KEYS.contains(&key) {
            issues.push(AttrIssue::with_help(
                arg.span,
                format!("unknown '@cfg' key '{key}'"),
                format!("valid keys: {}", CFG_KEYS.join(", ")),
            ));
            continue;
        }
        if attribute_text(arg).is_none() {
            issues.push(AttrIssue::new(
                arg.span,
                format!("'@cfg' key '{key}' expects a string or identifier"),
            ));
        }
    }
}

fn attribute_text(arg: &AttributeArg) -> Option<&str> {
    match &arg.value {
        AttributeValue::String(text) | AttributeValue::Identifier(text) => Some(text.as_str()),
        _ => None,
    }
}

fn is_c_identifier(name: &str) -> bool {
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    (first.is_ascii_alphabetic() || first == '_')
        && chars.all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
}

// ---------------------------------------------------------------------
// Lowering helpers used by the checker and the backends
// ---------------------------------------------------------------------

pub fn find<'a>(attrs: &'a [Attribute], name: &str) -> Option<&'a Attribute> {
    attrs.iter().find(|attr| attr.name == name)
}

pub fn has(attrs: &[Attribute], name: &str) -> bool {
    find(attrs, name).is_some()
}

pub fn export_name(attrs: &[Attribute]) -> Option<String> {
    find(attrs, "export_name").and_then(single_string)
}

pub fn calling_convention(attrs: &[Attribute]) -> Option<Cc> {
    find(attrs, "calling_convention")
        .and_then(single_string)
        .and_then(|name| Cc::parse(&name))
}

pub fn entry(attrs: &[Attribute]) -> Option<EntryKind> {
    find(attrs, "entry")
        .and_then(Attribute::positional)
        .and_then(|value| match value {
            AttributeValue::String(text) | AttributeValue::Identifier(text) => {
                EntryKind::parse(text)
            }
            _ => None,
        })
}

pub fn inline_kind(attrs: &[Attribute]) -> InlineKind {
    if has(attrs, "inline") {
        InlineKind::Inline
    } else if has(attrs, "noinline") {
        InlineKind::NoInline
    } else {
        InlineKind::None
    }
}

pub fn is_cold(attrs: &[Attribute]) -> bool {
    has(attrs, "cold")
}

pub fn is_nodiscard(attrs: &[Attribute]) -> bool {
    has(attrs, "nodiscard")
}

pub fn is_packed(attrs: &[Attribute]) -> bool {
    has(attrs, "packed")
}

/// `Some(reason)` when the declaration is deprecated, with an optional message.
pub fn deprecation(attrs: &[Attribute]) -> Option<Option<String>> {
    find(attrs, "deprecated").map(|attr| {
        attr.positional().and_then(|value| match value {
            AttributeValue::String(text) => Some(text.clone()),
            _ => None,
        })
    })
}

/// The attribute list of a program item.
pub fn item_attributes(item: &Item) -> &[Attribute] {
    match item {
        Item::Import(decl) => &decl.attributes,
        Item::Interface(decl) => &decl.attributes,
        Item::Mark(decl) => &decl.attributes,
        Item::Choice(decl) => &decl.attributes,
        Item::Opaque(decl) => &decl.attributes,
        Item::Global(decl) => &decl.attributes,
        Item::Function(decl) => &decl.attributes,
    }
}

fn cfg_attr_is_valid(attr: &Attribute) -> bool {
    if attr.args.is_empty() {
        return false;
    }
    for arg in &attr.args {
        let Some(key) = arg.key.as_deref() else {
            return false;
        };
        if !CFG_KEYS.contains(&key) {
            return false;
        }
        if attribute_text(arg).is_none() {
            return false;
        }
    }
    true
}

/// Whether every `@cfg` condition on `attrs` holds for `cfg`.
///
/// Keys and values are validated earlier by `validate_cfg`; an unknown key is
/// treated as "not satisfied" here as a defensive fallback, but the checker
/// reports it as an error. `os`/`arch`/`target_env` values are compared after
/// normalizing both sides so `x86-64` and `x86_64` mean the same arch.
pub fn cfg_allows(attrs: &[Attribute], cfg: &CfgSet) -> bool {
    let Some(attr) = find(attrs, "cfg") else {
        return true;
    };
    attr.args.iter().all(|arg| {
        let Some(key) = arg.key.as_deref() else {
            return false;
        };
        let Some(value) = attribute_text(arg) else {
            return false;
        };
        match key {
            "os" => normalize_os(cfg.os()) == normalize_os(value),
            "arch" => normalize_arch(cfg.arch()) == normalize_arch(value),
            "feature" => cfg.has_feature(value),
            "target_env" => cfg.target_env() == value,
            _ => false,
        }
    })
}

/// True only when there is a well-formed `@cfg` that is inactive for `cfg`.
/// Malformed `@cfg` returns false so the declaration stays visible for diagnostics.
pub fn cfg_is_definitely_inactive(attrs: &[Attribute], cfg: &CfgSet) -> bool {
    let Some(attr) = find(attrs, "cfg") else {
        return false;
    };
    cfg_attr_is_valid(attr) && !cfg_allows(attrs, cfg)
}

/// Drop declarations whose `@cfg` does not hold for `cfg`.
///
/// The filter runs before name resolution and type checking, so an inactive
/// declaration can reference names that do not exist on the active target.
pub fn filter_program(program: &Program, cfg: &CfgSet) -> Program {
    Program {
        items: program
            .items
            .iter()
            .filter(|item| !cfg_is_definitely_inactive(item_attributes(item), cfg))
            .cloned()
            .collect(),
    }
}

/// Warn when deprecated declarations are used and when `@nodiscard` results
/// are discarded as a bare statement expression.
pub fn usage_warnings(program: &Program) -> Vec<Diagnostic> {
    let mut deprecated: HashMap<String, Option<String>> = HashMap::new();
    let mut nodiscard: HashSet<String> = HashSet::new();
    for item in &program.items {
        if let Item::Function(decl) = item {
            if let Some(reason) = deprecation(&decl.attributes) {
                deprecated.insert(decl.name.clone(), reason);
            }
            if is_nodiscard(&decl.attributes) {
                nodiscard.insert(decl.name.clone());
            }
        }
    }
    if deprecated.is_empty() && nodiscard.is_empty() {
        return Vec::new();
    }

    let mut warnings = Vec::new();
    for item in &program.items {
        if let Item::Function(decl) = item {
            let mut scan = UsageScan {
                deprecated: &deprecated,
                nodiscard: &nodiscard,
                warnings: &mut warnings,
            };
            scan.block(&decl.body);
        }
    }
    warnings
}

struct UsageScan<'a> {
    deprecated: &'a HashMap<String, Option<String>>,
    nodiscard: &'a HashSet<String>,
    warnings: &'a mut Vec<Diagnostic>,
}

impl UsageScan<'_> {
    fn check_call(&mut self, callee: &Expr, span: Span) {
        // Collect candidate names for lookup: full ident (may include ::),
        // last segment, and member field for alias.fn() / ns.fn() forms.
        let mut names: Vec<String> = Vec::new();
        match &callee.kind {
            ExprKind::Ident(name) => {
                names.push(name.clone());
                if let Some(last) = name.rsplit("::").next() {
                    if last != name {
                        names.push(last.to_string());
                    }
                }
            }
            ExprKind::Member { base, field } => {
                if let ExprKind::Ident(base_name) = &base.kind {
                    names.push(format!("{}::{}", base_name, field));
                    names.push(field.clone());
                } else {
                    names.push(field.clone());
                }
            }
            _ => {}
        }
        for name in names {
            if let Some(reason) = self.deprecated.get(&name) {
                let message = match reason {
                    Some(reason) => format!("'{name}' is deprecated: {reason}"),
                    None => format!("'{name}' is deprecated"),
                };
                self.warnings.push(Diagnostic::warning(message, span));
                break;
            }
        }
    }
    fn block(&mut self, block: &Block) {
        for statement in &block.statements {
            self.stmt(statement);
        }
    }

    fn stmt(&mut self, statement: &Stmt) {
        match &statement.kind {
            StmtKind::Let { value, .. } => {
                if let Some(value) = value {
                    self.expr(value);
                }
            }
            StmtKind::Assign { target, value, .. } => {
                self.expr(target);
                self.expr(value);
            }
            StmtKind::Expr(expr) => {
                if let ExprKind::Call { callee, .. } = &expr.kind {
                    if let ExprKind::Ident(name) = &callee.kind {
                        if self.nodiscard.contains(name) {
                            self.warnings.push(Diagnostic::warning(
                                format!("the result of '@nodiscard' flow '{name}' is discarded"),
                                expr.span,
                            ));
                        }
                    }
                }
                self.expr(expr);
            }
            StmtKind::If {
                condition,
                then_block,
                else_branch,
            } => {
                self.expr(condition);
                self.block(then_block);
                match else_branch {
                    Some(ElseBranch::Block(block)) => self.block(block),
                    Some(ElseBranch::If(stmt)) => self.stmt(stmt),
                    None => {}
                }
            }
            StmtKind::While { condition, body } => {
                self.expr(condition);
                self.block(body);
            }
            StmtKind::ForRange {
                start, end, body, ..
            } => {
                self.expr(start);
                self.expr(end);
                self.block(body);
            }
            StmtKind::ForEach { iterable, body, .. } => {
                self.expr(iterable);
                self.block(body);
            }
            StmtKind::Protect(block) | StmtKind::Region(block) | StmtKind::Unsafe(block) => {
                self.block(block)
            }
            StmtKind::Guard { value, body, .. } => {
                self.expr(value);
                self.block(body);
            }
            StmtKind::Splice(expr) => self.expr(expr),
            StmtKind::Return(value) => {
                if let Some(value) = value {
                    self.expr(value);
                }
            }
            StmtKind::Continue | StmtKind::Break => {}
        }
    }

    fn expr(&mut self, expr: &Expr) {
        match &expr.kind {
            ExprKind::GenericType { .. } => {}
            ExprKind::Call { callee, args, .. } => {
                self.check_call(callee, expr.span);
                self.expr(callee);
                for arg in args {
                    self.expr(&arg.value);
                }
            }
            ExprKind::SliceLiteral { elements, .. } => {
                for element in elements {
                    self.expr(element);
                }
            }
            ExprKind::ArrayLiteral { kind, .. } => match kind {
                ArrayLiteralKind::Repeated(value, count) => {
                    self.expr(value);
                    self.expr(count);
                }
                ArrayLiteralKind::Explicit(elements) => {
                    for element in elements {
                        self.expr(element);
                    }
                }
            },
            ExprKind::InterfaceLiteral { fields, .. } => {
                for field in fields {
                    self.expr(&field.value);
                }
            }
            ExprKind::Unary { operand, .. } => self.expr(operand),
            ExprKind::Binary { left, right, .. } => {
                self.expr(left);
                self.expr(right);
            }
            ExprKind::Cast { expr, .. } => self.expr(expr),
            ExprKind::Alloc { target, count, .. } => {
                self.expr(target);
                self.expr(count);
            }
            ExprKind::Move(inner) | ExprKind::Copy(inner) | ExprKind::Comptime(inner) => {
                self.expr(inner)
            }
            ExprKind::Member { base, .. } => self.expr(base),
            ExprKind::Index { base, index } => {
                self.expr(base);
                self.expr(index);
            }
            ExprKind::Quote(block) => self.block(block),
            ExprKind::Unquote(inner) => self.expr(inner),
            ExprKind::Int(_)
            | ExprKind::Float(_)
            | ExprKind::Bool(_)
            | ExprKind::String(_)
            | ExprKind::Char(_)
            | ExprKind::Ident(_) => {}
        }
    }
}
