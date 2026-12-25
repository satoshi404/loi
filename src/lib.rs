//! Loi compiler.

pub mod abi;
pub mod asm;
pub mod ast;
pub mod attributes;
pub mod bindings;
pub mod checker;
pub mod codegen;
pub mod complete;
pub mod completion_context;
pub mod const_eval;
pub mod diagnostic;
pub mod expand;
pub mod flow;
pub mod format;
pub mod imports;
pub mod ir;
pub mod lexer;
pub mod lint;
pub mod llvm;
pub mod lsp_info;
pub mod lsp_launcher;
pub mod modules;
pub mod monomorphize;
pub mod optimize;
pub mod package;
pub mod parser;
pub mod pretty;
pub mod token;
pub mod types;

pub use asm::{generate_asm, generate_asm_from_program};
pub use ast::*;
pub use checker::{
    check, check_expanded, check_expanded_with_warnings_from, check_with_warnings,
    check_with_warnings_from,
};
pub use codegen::{
    CodegenError, generate_c, generate_c_prepared, generate_c_subset, generate_c_subset_prepared,
    generate_c_with_source, generate_header, generate_header_named, generate_header_prepared,
    generate_ir, prepare_codegen_program,
};
pub use complete::{
    CompletionItem, argument_completions, completions, member_completions, scope_bindings,
    to_json as completions_to_json, type_completions,
};
pub use diagnostic::{ColorChoice, Diagnostic, ErrorFormat, Severity};
pub use expand::expand_program;
pub use ir::{IrBuilder, IrModule};
pub use lexer::{Comment, LexError, Lexer, tokenize, tokenize_with_comments};
pub use llvm::{
    LlvmTarget, generate_llvm_ir, generate_llvm_ir_with, generate_llvm_ir_with_source,
    generate_llvm_ir_with_source_target, generate_llvm_ir_with_subset, helper_symbols_in_c_sources,
};
pub use attributes::{CfgSet, Target};
pub use lsp_info::{InfoKind, info_json as lsp_info_json};
pub use monomorphize::{
    instantiation_name, monomorphize, monomorphize_for_check, monomorphize_with_instances,
};
pub use parser::{ParseError, Parser, parse};
pub use pretty::{format_expr, format_program, format_program_with_comments, format_type};
pub use token::{Token, TokenKind};
pub use types::{CallbackSig, Ty, assignable, common_numeric};

pub use package::{
    PackageBuildConfig, PackageManager, ResolvedDependency,
    cache::PackageCache,
    error::{PackageError, PackageResult},
    graph::PackageGraph,
    lock::Lockfile,
    manifest::{DependencySpec, DetailedDependency, Manifest, SourceKind},
    resolver::ResolvedPackage,
    source::{
        FetchedPackage, GitSource, LocalSource, RegistrySource, Source, UrlSource, source_from_spec,
    },
};
