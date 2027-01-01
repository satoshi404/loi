//! Semantic analysis: names, types, directions and ownership.
//!
//! The checker performs three passes over the AST:
//!
//! 1. collect interface and function names (so declarations can refer to each
//!    other regardless of order);
//! 2. resolve interface fields and function signatures;
//! 3. check interface defaults and function bodies.
//!
//! Body checking includes the core ownership rules: path-sensitive move
//! liveness, branch-aware definite assignment and definite return, exclusive
//! `out`/`inout` arguments, cross-function parameter consumption, the ban on
//! implicit composite copies, and `protect`/`alloc` region tracking with escape
//! analysis, including taint propagation through consumed `inout` arguments.

mod api;
mod async_signatures;
mod attributes;
mod call_checks;
mod literals;
mod call_args;
mod paths;
mod calls;
mod bodies;
mod effects;
mod expressions;
mod flow_summary;
mod interfaces;
mod lvalues;
mod names;
mod regions;
mod resolve;
mod resources;
mod scope;
mod statements;
mod state;

pub use api::*;
pub use effects::intrinsic_names;
pub(crate) use effects::*;
pub(crate) use paths::*;
pub(crate) use state::*;

use std::collections::{BTreeSet, HashMap, HashSet};

use crate::ast::*;
use crate::diagnostic::Diagnostic;
use crate::flow::{
    Borrow, BorrowMode, DataPath, FlowEffect, FlowSummary, IndexKey, LoanDestination, LoanSource,
    PathSegment,
};
use crate::types::{self, CallbackSig, ComparisonEnv, Ty};

#[derive(Debug, Clone)]
pub(crate) struct FieldInfo {
    name: String,
    ty: Ty,
    has_default: bool,
    span: Span,
}

#[derive(Debug, Clone)]
pub(crate) struct InterfaceInfo {
    span: Span,
    fields: Vec<FieldInfo>,
    field_index: HashMap<String, usize>,
}

/// A `mark` declaration after variant resolution.
#[derive(Debug, Clone)]
pub(crate) struct MarkInfo {
    variants: HashMap<String, Span>,
}

/// A `choice` declaration after variant resolution.
#[derive(Debug, Clone)]
pub(crate) struct ChoiceInfo {
    variants: HashMap<String, ChoiceVariantInfo>,
}

#[derive(Debug, Clone)]
pub(crate) struct ChoiceVariantInfo {
    /// Payload type; `None` for a payload-free variant such as `Nil`.
    ty: Option<Ty>,
}

#[derive(Debug, Clone)]
pub(crate) struct ParamSig {
    name: String,
    direction: Direction,
    /// For a variadic parameter this is the slice `[]T` seen by the flow body.
    ty: Ty,
    variadic: bool,
    /// ABI hint: `"data"` passes a slice buffer pointer (`T *`) instead of
    /// `LoiSlice`. Only valid on `extern flow` slice parameters.
    c_pass: Option<String>,
}

#[derive(Debug, Clone)]
pub(crate) struct FunctionSig {
    span: Span,
    params: Vec<ParamSig>,
    return_type: Ty,
    async_: bool,
    external: bool,
    io: bool,
    allocates: bool,
    /// `protect flow`: the body uses the caller's protected region.
    protect: bool,
    /// `unsafe flow`: the body performs operations that need explicit
    /// authorization. Independent from `protect`.
    unsafe_: bool,
    /// `comptime protect flow`: compile-time evaluation with a temporary arena.
    comptime_protect: bool,
}

#[derive(Debug, Clone)]
pub(crate) struct VarInfo {
    ty: Ty,
    mutable: bool,
    initialized: bool,
    direction: Option<Direction>,
    span: Span,
    /// Paths moved out of this variable, with the move site. A path without
    /// segments means the whole variable.
    moved: HashMap<DataPath, Span>,
    /// Lexical block or `protect` region where this variable's storage lives;
    /// `None` means a parameter or the caller.
    home_region: Option<usize>,
    /// `protect` allocations or block-local slice literals reachable through
    /// this variable.
    taints: Vec<RegionTaint>,
    /// Storage borrowed by slice views held in this variable. Each loan keeps
    /// the source place alive for as long as the view variable is in scope.
    views: Vec<ViewLoan>,
    /// Top-level bindings are stored in the base scope. Their move state is
    /// never recorded: ownership is tracked per function body.
    is_global: bool,
}

#[derive(Debug, Clone)]
pub(crate) struct RegionTaint {
    path: DataPath,
    region: usize,
}

/// A slice view that aliases storage owned by another place.
#[derive(Debug, Clone)]
pub(crate) struct ViewLoan {
    /// Root variable whose storage is borrowed.
    source: String,
    /// Typed root-relative path of the borrowed place. A path without segments
    /// means the whole root.
    path: DataPath,
    /// Holder-relative typed path of the slot storing this view. Kept separate
    /// from `path`: a view of `x` stored in `s.a` borrows `x` but lives in `a`.
    slot: DataPath,
    /// Where the view was created, used for the diagnostic label.
    span: Span,
}

/// A `<-` source and the root-relative place whose storage was borrowed.
///
/// Keeping the path here is what lets a durable `Borrow` name `p.left` instead
/// of collapsing every loan to the whole parameter.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct ViewSource {
    index: usize,
    path: DataPath,
}

impl ViewSource {
    fn whole(index: usize) -> Self {
        Self {
            index,
            path: DataPath::default(),
        }
    }

    fn extended_by(&self, relative: &DataPath) -> Self {
        Self {
            index: self.index,
            path: self.path.append_relative(relative),
        }
    }

    /// Re-root this source on the parameter name used by the caller.
    fn data_path(&self, root: &str) -> DataPath {
        self.path.clone().with_root(root)
    }
}

/// A view reaching a `->` parameter together with the holder's slot.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct ViewOutLoan {
    slot: DataPath,
    source: ViewSource,
}

/// Mutable state used while summarizing view flow inside one function scan.
///
/// It is temporary scan state, not a durable contract: the durable result is
/// recorded as `Borrow` effects in `FlowSummary`.
#[derive(Debug, Default)]
pub(crate) struct ViewScanState {
    /// Sources whose views a local may carry.
    locals: HashMap<String, BTreeSet<ViewSource>>,
    /// Sources reaching each `->` parameter, with the slot that stores them.
    out: HashMap<String, BTreeSet<ViewOutLoan>>,
}

/// Why a region exists. Lexical blocks own slice-literal storage; `protect`
/// blocks own `alloc` storage. Both are checked for escape, but the diagnostic
/// names the kind so the fix is clear.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RegionKind {
    Block,
    Protect,
    /// A region whose allocations may escape the block; the arena is not
    /// restored at the closing brace (cleanup happens at function return).
    Region,
}

/// Effects collected from one function body before body checking.
#[derive(Default)]
pub(crate) struct FunctionScan {
    /// An `alloc` or slice-cloning `clone` outside every lexical `protect`.
    direct_alloc: bool,
    /// A slice-cloning `clone` anywhere in this function.
    clone_direct: bool,
    /// Calls made outside every lexical `protect`.
    unguarded_deps: Vec<String>,
    /// Every called function name.
    calls: HashSet<String>,
    /// Typed places consumed by `give(...)` in this body, paired with root name.
    moved_places: HashSet<(String, DataPath)>,
    /// Typed places assigned in this body, paired with root name.
    written_places: HashSet<(String, DataPath)>,
    /// Typed places initialized by `alloc(-> place, ...)`, paired with root name.
    initialized_places: HashSet<(String, DataPath)>,
    /// Whether a value reaches a `=>` result in this body.
    produces_result: bool,
    /// Places where this body delivers a value to the caller: writes and
    /// allocations into a `->` parameter and the `=>` result. Routed to
    /// `ResultEffects` by the fixpoint as `PRODUCE` effects.
    produced_places: HashSet<(String, DataPath)>,
    /// Call sites with the direction and typed place of every argument.
    call_args: Vec<CallSiteScan>,
    /// Whether returning a place transfers ownership (composite return type).
    returns_composite: bool,
    /// `<-` parameter name to its parameter index. Used to record which parts
    /// of a borrowed parameter the body actually reads.
    read_params: HashMap<String, usize>,
    /// Per `<-` parameter index, the typed places the body reads directly
    /// (excluding whole-value `<-` arguments refined by the fixpoint).
    direct_reads: Vec<HashSet<DataPath>>,
    /// Sources that reached a `=>` result in the current scan iteration.
    view_returned: BTreeSet<ViewSource>,
    /// View sources carried by locals and `->` parameters in this iteration.
    views: ViewScanState,
}

impl FunctionScan {
    fn record_reads(&mut self, expr: &Expr) {
        collect_direct_reads(expr, &self.read_params, &mut self.direct_reads);
    }
}

pub(crate) struct CallSiteScan {
    callee: String,
    args: Vec<(Direction, Option<(String, DataPath)>)>,
}

pub(crate) struct LvalueInfo {
    ty: Ty,
    root: Option<String>,
    /// Path relative to the root variable. `Some("")` is the whole variable.
    path: Option<String>,
    /// The place is reached through a raw pointer, so it has no tracked root
    /// variable and its writes bypass variable ownership rules.
    indirect: bool,
    /// The place contains an unknown name, so later errors about this place
    /// would only cascade from the first diagnostic.
    poisoned: bool,
}

#[derive(Clone, Copy)]
pub(crate) enum NameSpace {
    Variable,
    Function,
    Type,
}

#[derive(Debug, Clone)]
pub(crate) struct ControlState {
    initialized: bool,
    moved: HashMap<DataPath, Span>,
    taints: Vec<RegionTaint>,
    views: Vec<ViewLoan>,
}

/// One active `guard` binding in a function body.
pub(crate) struct GuardCleanup {
    name: String,
    release: String,
}

#[cfg(test)]
mod flow_integration_tests;
