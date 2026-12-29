use super::*;

impl Checker {
    // ------------------------------------------------------------------
    // Function-effect prepass
    // ------------------------------------------------------------------
    /// Compute one durable `FlowSummary` per canonical function before bodies
    /// are checked.
    ///
    /// Allocation: an allocation in a callee belongs to the nearest `protect`
    /// of its caller, so a non-entry function may contain an unguarded `alloc`
    /// as long as every caller provides a region. `main` is the only entry: an
    /// uncalled helper may rely on its caller's region regardless of
    /// visibility. This lets exported library allocators be `open` while Loi
    /// callers are still checked: an unguarded call propagates the effect to
    /// `main`, which is rejected. A foreign caller of an exported allocator
    /// must provide the `protect` region by contract.
    ///
    /// Ownership: a parameter is *consumed* when the function moves from it,
    /// directly or through another call. Consumption is path-sensitive: moving
    /// a field does not kill the rest of the value. At a call site only the
    /// consumed paths of an `out` or `inout` argument are moved for the caller.
    ///
    /// A single visitor over each body records allocation, consumption, reads
    /// and borrowed-view effects. One monotone fixpoint joins those effects
    /// along calls, including recursion, directly into `FlowSummary`.
    /// `FunctionScan` and `ViewScanState` exist only while a body is scanned.
    fn apply_view_returned(
        &mut self,
        param_list: &[(String, Direction, Ty)],
        param_names: &[String],
        scan: &FunctionScan,
        next: &mut FlowSummary,
    ) {
for source in &scan.view_returned {
                        let source_name =
                            param_names.get(source.index).cloned().unwrap_or_default();
                        let source_path = source.data_path(&source_name);
                        next.record_param_effect(
                            source.index,
                            FlowEffect::Escape(source_path.clone()),
                        );
                        next.record_param_effect(
                            source.index,
                            FlowEffect::Borrow(Borrow {
                                source: LoanSource::Param {
                                    index: source.index,
                                    path: source_path,
                                },
                                holder: DataPath::new("result"),
                                destination: LoanDestination::Result,
                                mode: BorrowMode::Shared,
                                escaped: true,
                            }),
                        );
                    }
    }

    fn apply_views_out(
        &mut self,
        param_list: &[(String, Direction, Ty)],
        param_names: &[String],
        scan: &FunctionScan,
        next: &mut FlowSummary,
        signature: Option<&FunctionSig>,
    ) {
for (holder_name, loans) in &scan.views.out {
                    let Some((destination, _)) = param_list
                        .iter()
                        .enumerate()
                        .find(|(_, (param, _, _))| param == holder_name)
                    else {
                        continue;
                    };
                    if !signature
                        .as_ref()
                        .and_then(|sig| sig.params.get(destination))
                        .is_some_and(|param| self.type_contains_slice(&param.ty))
                    {
                        continue;
                    }
                    for loan in loans {
                        let source_name = param_names
                            .get(loan.source.index)
                            .cloned()
                            .unwrap_or_default();
                        let source_path = loan.source.data_path(&source_name);
                        next.record_param_effect(
                            loan.source.index,
                            FlowEffect::Escape(source_path.clone()),
                        );
                        next.record_param_effect(
                            loan.source.index,
                            FlowEffect::Borrow(Borrow {
                                source: LoanSource::Param {
                                    index: loan.source.index,
                                    path: source_path,
                                },
                                holder: loan.slot.clone().with_root(holder_name.clone()),
                                destination: LoanDestination::OutParam(destination),
                                mode: BorrowMode::Shared,
                                escaped: true,
                            }),
                        );
                    }
                }
    }

    fn apply_basic_effects(
        &mut self,
        param_list: &[(String, Direction, Ty)],
        param_names: &[String],
        scan: &FunctionScan,
        next: &mut FlowSummary,
        signature: Option<&FunctionSig>,
    ) {
for (root, path) in &scan.moved_places {
                    let Some((index, (_, direction, ty))) = param_list
                        .iter()
                        .enumerate()
                        .find(|(_, (param, _, _))| param == root)
                    else {
                        continue;
                    };
                    if *direction == Direction::In || !self.move_consumes_place(ty, path) {
                        continue;
                    }
                    next.record_param_effect(
                        index,
                        FlowEffect::Move(path.clone().with_root(param_names[index].clone())),
                    );
                }

                let external = signature.as_ref().is_some_and(|sig| sig.external);
                if external {
                    // An extern body is empty by construction; silence is not
                    // evidence of no effects. Flag the uncertainty and keep a
                    // conservative whole-value effect for every direction.
                    next.unknown_effects = true;
                    for (index, (_, direction, _)) in param_list.iter().enumerate() {
                        let whole = DataPath::new(param_names[index].clone());
                        let effect = match direction {
                            Direction::In => FlowEffect::Read(whole),
                            Direction::Out => FlowEffect::Init(whole),
                            Direction::Inout => FlowEffect::Write(whole),
                        };
                        next.record_param_effect(index, effect);
                    }
                }
                for (index, direct) in scan.direct_reads.iter().enumerate() {
                    for relative in direct {
                        next.record_param_effect(
                            index,
                            FlowEffect::Read(
                                relative.clone().with_root(param_names[index].clone()),
                            ),
                        );
                    }
                }
    }

    fn apply_written_initialized(
        &mut self,
        param_list: &[(String, Direction, Ty)],
        param_names: &[String],
        scan: &FunctionScan,
        next: &mut FlowSummary,
    ) {
for (root, path) in &scan.written_places {
                    let Some((index, (_, direction, _))) = param_list
                        .iter()
                        .enumerate()
                        .find(|(_, (param, _, _))| param == root)
                    else {
                        continue;
                    };
                    if *direction == Direction::In {
                        continue;
                    }
                    next.record_param_effect(
                        index,
                        FlowEffect::Write(path.clone().with_root(param_names[index].clone())),
                    );
                }
                for (root, path) in &scan.initialized_places {
                    let Some((index, (_, direction, _))) = param_list
                        .iter()
                        .enumerate()
                        .find(|(_, (param, _, _))| param == root)
                    else {
                        continue;
                    };
                    if *direction == Direction::In {
                        continue;
                    }
                    let place = path.clone().with_root(param_names[index].clone());
                    let effect = if *direction == Direction::Out {
                        FlowEffect::Init(place)
                    } else {
                        // An `alloc` into an existing `<->` place overwrites it.
                        FlowEffect::Write(place)
                    };
                    next.record_param_effect(index, effect);
                }
    }

    fn apply_call_args_reads(
        &mut self,
        param_list: &[(String, Direction, Ty)],
        param_names: &[String],
        scan: &FunctionScan,
        next: &mut FlowSummary,
        summaries: &HashMap<String, FlowSummary>,
    ) {
for site in &scan.call_args {
                    let Some(callee_summary) = summaries.get(&site.callee) else {
                        continue;
                    };
                    let Some(callee_signature) = self.functions.get(&site.callee) else {
                        continue;
                    };
                    for (index, arg) in site.args.iter().enumerate() {
                        let callee_moves: Vec<DataPath> = callee_summary
                            .params
                            .get(index)
                            .map(|param| param.moves.iter().cloned().collect())
                            .unwrap_or_default();
                        if callee_moves.is_empty() {
                            continue;
                        }
                        let direction = callee_signature
                            .params
                            .get(index)
                            .map(|param| param.direction)
                            .unwrap_or(Direction::In);
                        if !matches!(direction, Direction::Out | Direction::Inout) {
                            continue;
                        }
                        let (_, Some((arg_root, arg_path))) = &arg else {
                            continue;
                        };
                        let Some((position, (_, caller_direction, _))) = param_list
                            .iter()
                            .enumerate()
                            .find(|(_, (param, _, _))| param == arg_root)
                        else {
                            continue;
                        };
                        if *caller_direction == Direction::In {
                            continue;
                        }
                        for callee_path in callee_moves {
                            let base = arg_path.clone().with_root(param_names[position].clone());
                            next.record_param_effect(
                                position,
                                FlowEffect::Move(base.append_relative(&callee_path)),
                            );
                        }
                    }
                }
    }

    fn apply_call_args_writes(
        &mut self,
        param_list: &[(String, Direction, Ty)],
        param_names: &[String],
        scan: &FunctionScan,
        next: &mut FlowSummary,
        summaries: &HashMap<String, FlowSummary>,
    ) {
for site in &scan.call_args {
                    for (index, arg) in site.args.iter().enumerate() {
                        if arg.0 != Direction::In {
                            continue;
                        }
                        let Some((arg_root, arg_path)) = &arg.1 else {
                            continue;
                        };
                        let Some((caller_index, (_, caller_direction, _))) = param_list
                            .iter()
                            .enumerate()
                            .find(|(_, (param, _, _))| param == arg_root)
                        else {
                            continue;
                        };
                        if *caller_direction != Direction::In {
                            continue;
                        }
                        // An unknown callee (intrinsic or external flow) may
                        // read the whole borrowed value: stay conservative.
                        let effective: Vec<DataPath> = summaries
                            .get(&site.callee)
                            .and_then(|summary| summary.params.get(index))
                            .map(|param| param.reads.iter().cloned().collect())
                            .unwrap_or_else(|| vec![DataPath::new(String::new())]);
                        for callee_path in effective {
                            let base = arg_path
                                .clone()
                                .with_root(param_names[caller_index].clone());
                            next.record_param_effect(
                                caller_index,
                                FlowEffect::Read(base.append_relative(&callee_path)),
                            );
                        }
                    }
                }
    }

    fn apply_call_arg_effect(
        site: &CallSiteScan,
        index: usize,
        arg: &(Direction, Option<(String, DataPath)>),
        callee_summary: &FlowSummary,
        callee_signature: &FunctionSig,
        param_list: &[(String, Direction, Ty)],
        param_names: &[String],
        next: &mut FlowSummary,
    ) {
let Some((arg_root, arg_path)) = &arg.1 else {
                            return;
                        };
                        let Some((caller_index, (_, caller_direction, _))) = param_list
                            .iter()
                            .enumerate()
                            .find(|(_, (param, _, _))| param == arg_root)
                        else {
                            return;
                        };
                        if *caller_direction == Direction::In && arg.0 != Direction::In {
                            return;
                        }
                        let Some(callee_param) = callee_summary.params.get(index) else {
                            return;
                        };
                        let callee_direction = callee_signature
                            .params
                            .get(index)
                            .map(|param| param.direction)
                            .unwrap_or(Direction::In);
                        let paths = |set: &crate::flow::DataPathSet| -> Vec<DataPath> {
                            set.iter().cloned().collect()
                        };
                        let mut effects: Vec<FlowEffect> = Vec::new();
                        if *caller_direction != Direction::In
                            && !matches!(callee_direction, Direction::In)
                        {
                            for path in paths(&callee_param.writes) {
                                effects.push(FlowEffect::Write(path));
                            }
                            for path in paths(&callee_param.inits) {
                                let effect = if *caller_direction == Direction::Out {
                                    FlowEffect::Init(path)
                                } else {
                                    FlowEffect::Write(path)
                                };
                                effects.push(effect);
                            }
                        }
                        for path in paths(&callee_param.escapes) {
                            effects.push(FlowEffect::Escape(path));
                        }
                        for borrow in &callee_param.borrows {
                            if borrow.escaped
                                && let Some(path) = borrow.source_path()
                            {
                                effects.push(FlowEffect::Escape(path.clone()));
                            }
                        }
                        for effect in effects {
                            for path in effect.paths() {
                                let base = arg_path
                                    .clone()
                                    .with_root(param_names[caller_index].clone());
                                let mapped_path = base.append_relative(path);
                                let mapped = match &effect {
                                    FlowEffect::Write(_) => FlowEffect::Write(mapped_path),
                                    FlowEffect::Init(_) => FlowEffect::Init(mapped_path),
                                    FlowEffect::Escape(_) => FlowEffect::Escape(mapped_path),
                                    _ => unreachable!("only mappable effects are queued"),
                                };
                                next.record_param_effect(caller_index, mapped);
                            }
                        }
    }

    fn apply_call_arg_effects(
        &mut self,
        site: &CallSiteScan,
        param_list: &[(String, Direction, Ty)],
        param_names: &[String],
        next: &mut FlowSummary,
        summaries: &HashMap<String, FlowSummary>,
    ) {
let Some(callee_summary) = summaries.get(&site.callee) else {
                        // Intrinsics are known compiler operations; any other
                        // name without a summary is genuinely unknown.
                        if !is_intrinsic_name(&site.callee) {
                            next.unknown_effects = true;
                            for arg in &site.args {
                                if !matches!(arg.0, Direction::Out | Direction::Inout) {
                                    continue;
                                }
                                let Some((arg_root, _)) = &arg.1 else {
                                    continue;
                                };
                                let Some((caller_index, (_, caller_direction, _))) = param_list
                                    .iter()
                                    .enumerate()
                                    .find(|(_, (param, _, _))| param == arg_root)
                                else {
                                    continue;
                                };
                                if *caller_direction == Direction::In {
                                    continue;
                                }
                                let whole = DataPath::new(param_names[caller_index].clone());
                                let effect = if arg.0 == Direction::Out {
                                    FlowEffect::Init(whole)
                                } else {
                                    FlowEffect::Write(whole)
                                };
                                next.record_param_effect(caller_index, effect);
                            }
                        }
                        return;
                    };
                    let Some(callee_signature) = self.functions.get(&site.callee) else {
                        return;
                    };
                    for (index, arg) in site.args.iter().enumerate() {
                        Self::apply_call_arg_effect(site, index, arg, callee_summary, callee_signature, param_list, param_names, next);
                    }
                    if callee_summary.unknown_effects {
                        next.unknown_effects = true;
                    }
                    if callee_summary.result.produces {
                        next.result.produces = true;
                    }
                    // A produced path names the callee's `->` destination (or
                    // "result"). Re-root it on the caller argument so the
                    // durable contract describes the place this flow writes.
                    for produced in callee_summary.result.paths.iter() {
                        let mapped = if produced.root == "result" {
                            Some(produced.clone())
                        } else {
                            let Some(arg) = callee_signature
                                .params
                                .iter()
                                .position(|param| param.name == produced.root)
                                .and_then(|index| site.args.get(index))
                            else {
                                continue;
                            };
                            if !matches!(arg.0, Direction::Out | Direction::Inout) {
                                continue;
                            }
                            let Some((arg_root, arg_path)) = &arg.1 else {
                                continue;
                            };
                            let Some((caller_index, (_, caller_direction, _))) = param_list
                                .iter()
                                .enumerate()
                                .find(|(_, (param, _, _))| param == arg_root)
                            else {
                                continue;
                            };
                            if *caller_direction == Direction::In {
                                continue;
                            }
                            let base = arg_path
                                .clone()
                                .with_root(param_names[caller_index].clone());
                            Some(base.append_relative(produced))
                        };
                        if let Some(mapped) = mapped {
                            next.record_result_effect(FlowEffect::Produce(mapped));
                        }
                    }
    }

    fn apply_call_args_effects(
        &mut self,
        param_list: &[(String, Direction, Ty)],
        param_names: &[String],
        scan: &FunctionScan,
        next: &mut FlowSummary,
        summaries: &HashMap<String, FlowSummary>,
    ) {
    for site in &scan.call_args {
        self.apply_call_arg_effects(site, param_list, param_names, next, summaries);
    }

    }

    fn apply_alloc_clone(
        &mut self,
        param_list: &[(String, Direction, Ty)],
        param_names: &[String],
        scan: &FunctionScan,
        next: &mut FlowSummary,
        summaries: &HashMap<String, FlowSummary>,
    ) {
if scan.produces_result {
                    next.result.produces = true;
                }
                for (root, path) in &scan.produced_places {
                    next.record_result_effect(FlowEffect::Produce(
                        path.clone().with_root(root.clone()),
                    ));
                }

                if scan.direct_alloc {
                    next.allocations = true;
                    next.unguarded_allocations = true;
                }
                if scan.clone_direct {
                    next.allocations = true;
                    next.clone_allocations = true;
                }
                for callee in &scan.unguarded_deps {
                    if summaries
                        .get(callee)
                        .is_some_and(|summary| summary.unguarded_allocations)
                    {
                        next.allocations = true;
                        next.unguarded_allocations = true;
                    }
                }
                for callee in &scan.calls {
                    if let Some(callee_summary) = summaries.get(callee) {
                        if callee_summary.clone_allocations {
                            next.allocations = true;
                            next.clone_allocations = true;
                        }
                        // Contracts are transitive: a helper cannot hide the
                        // `protect`/`unsafe` requirements of what it calls.
                        next.requires_protect |= callee_summary.requires_protect;
                        next.requires_comptime_protect |= callee_summary.requires_comptime_protect;
                        next.requires_unsafe |= callee_summary.requires_unsafe;
                    }
                }

                self.apply_call_args_reads(param_list, &param_names, &scan, next, &summaries);
                self.apply_call_args_writes(param_list, &param_names, &scan, next, &summaries);
                self.apply_call_args_effects(param_list, &param_names, &scan, next, &summaries);
    }

    fn process_function_summary(
        &mut self,
        name: &str,
        params: &HashMap<String, Vec<(String, Direction, Ty)>>,
        bodies: &HashMap<String, &Block>,
        local_types: &HashMap<String, Vec<(String, Ty)>>,
        globals: &[(String, Ty)],
        summaries: &HashMap<String, FlowSummary>,
    ) -> FlowSummary {
let param_list = params.get(name).expect("function parameters");
                let signature = self.functions.get(name).cloned();
                let borrowed_params: HashMap<String, usize> = param_list
                    .iter()
                    .enumerate()
                    .filter(|(_, (_, direction, _))| *direction == Direction::In)
                    .map(|(index, (param, _, _))| (param.clone(), index))
                    .collect();
                let out_params: HashSet<String> = param_list
                    .iter()
                    .filter(|(_, direction, _)| *direction == Direction::Out)
                    .map(|(param, _, _)| param.clone())
                    .collect();
                let mut scan = FunctionScan {
                    returns_composite: signature
                        .as_ref()
                        .map(|sig| is_composite(&sig.return_type))
                        .unwrap_or(false),
                    read_params: borrowed_params.clone(),
                    direct_reads: vec![HashSet::new(); param_list.len()],
                    ..FunctionScan::default()
                };
                let mut locals: HashMap<String, Ty> = local_types
                    .get(name)
                    .cloned()
                    .unwrap_or_default()
                    .into_iter()
                    .collect();
                locals.extend(globals.iter().cloned());
                let body = bodies.get(name).expect("function body");
                {
                    let ctx = FlowScanCtx {
                        params: &borrowed_params,
                        out_params: &out_params,
                        summaries: &summaries,
                    };
                    scan.view_returned =
                        scan_block_effects(self, &ctx, body, 0, &mut scan, &mut locals);
                }

                let param_names: Vec<String> = param_list
                    .iter()
                    .map(|(param, _, _)| param.clone())
                    .collect();
                let mut next = summaries
                    .get(name)
                    .cloned()
                    .unwrap_or_else(|| FlowSummary::with_params(param_list.len()));
                if let Some(ref signature) = signature {
                    next.requires_protect |= signature.protect || signature.comptime_protect;
                    next.requires_comptime_protect |= signature.comptime_protect;
                    next.requires_unsafe |= signature.unsafe_;
                }

                self.apply_basic_effects(param_list, &param_names, &scan, &mut next, signature.as_ref());
                self.apply_written_initialized(param_list, &param_names, &scan, &mut next);
                self.apply_alloc_clone(param_list, &param_names, &scan, &mut next, &summaries);
                if signature.as_ref().is_some_and(|sig| self.type_contains_slice(&sig.return_type)) {
        self.apply_view_returned(param_list, &param_names, &scan, &mut next);
                }
        self.apply_views_out(param_list, &param_names, &scan, &mut next, signature.as_ref());
        next
    }

    pub(crate) fn analyze_flow_summaries(&mut self, program: &Program) {
        let globals: Vec<(String, Ty)> = program
            .items
            .iter()
            .filter_map(|item| match item {
                Item::Global(global) => {
                    let ty = global
                        .ty
                        .as_ref()
                        .map(|ty| self.resolve_type_pure(ty))
                        .unwrap_or_else(|| self.scan_expr_ty(&global.value, &HashMap::new()));
                    Some((global.name.clone(), ty))
                }
                _ => None,
            })
            .collect();

        let mut bodies: HashMap<String, &Block> = HashMap::new();
        let mut params: HashMap<String, Vec<(String, Direction, Ty)>> = HashMap::new();
        let mut local_types: HashMap<String, Vec<(String, Ty)>> = HashMap::new();
        let mut spans: Vec<(String, Span)> = Vec::new();

        for item in &program.items {
            let Item::Function(decl) = item else {
                continue;
            };
            if !self.is_canonical_function(&decl.name, decl.span) {
                continue;
            }
            let Some(signature) = self.functions.get(&decl.name) else {
                continue;
            };
            let param_list = decl
                .params
                .iter()
                .enumerate()
                .map(|(index, param)| {
                    let ty = signature
                        .params
                        .get(index)
                        .map(|sig| sig.ty.clone())
                        .unwrap_or(Ty::Error);
                    (param.name.clone(), param.direction, ty)
                })
                .collect::<Vec<_>>();
            bodies.insert(decl.name.clone(), &decl.body);
            local_types.insert(
                decl.name.clone(),
                signature
                    .params
                    .iter()
                    .map(|param| (param.name.clone(), param.ty.clone()))
                    .collect(),
            );
            params.insert(decl.name.clone(), param_list);
            spans.push((decl.name.clone(), decl.span));
        }

        let mut names: Vec<String> = params.keys().cloned().collect();
        names.sort();
        let mut summaries: HashMap<String, FlowSummary> = params
            .iter()
            .map(|(name, list)| (name.clone(), FlowSummary::with_params(list.len())))
            .collect();

        loop {
            let mut changed = false;
            for name in &names {
                let next = self.process_function_summary(name, &params, &bodies, &local_types, &globals, &summaries);
                if next != *summaries.get(name).expect("existing summary") {
                    changed = true;
                    *summaries.get_mut(name).expect("existing summary") = next;
                }
            }
            if !changed {
                break;
            }
        }

        for (name, span) in &spans {
            // `main` is the only entry point for this check. An uncalled helper
            // can only run when another Loi function calls it, so its caller's
            // `protect` is available even when the helper is exported.
            if name == "main"
                && summaries
                    .get(name)
                    .is_some_and(|summary| summary.unguarded_allocations)
            {
                self.error(
                    *span,
                    format!("function '{name}' can allocate outside a 'protect' block"),
                );
            }
        }

        self.flow_summaries = summaries;
    }
}
