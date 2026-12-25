//! Native adaptation of ScriptingContext::performRegistration. Protocol
//! generators stay with their ScriptAsset; only utility values enter require.
use super::*;
use std::collections::HashMap;

const DEPENDENCIES: &str = "_RIVE_REGISTRATION_DEPENDENCIES";

pub(super) struct RegisteredProtocolProgram {
    pub vm: Rc<()>,
    pub program: ScriptProgram,
}

struct RegistrationScope {
    lua: Lua,
    previous: Value,
}
impl Drop for RegistrationScope {
    fn drop(&mut self) {
        // Restore an enclosing registration scope during nested host calls.
        let _ = self
            .lua
            .set_named_registry_value(DEPENDENCIES, self.previous.clone());
    }
}

struct RegistrationEntry<'a> {
    name: &'a str,
    bytecode: &'a [u8],
    signature: Option<&'a [u8; crate::envelope::SIGNATURE_SIZE]>,
    is_protocol: bool,
    missing_dependencies: &'a [String],
}

pub(super) fn register(
    vm: &ScriptVm,
    scripts: &[ScriptAssetRegistration<'_>],
) -> Vec<ScriptAssetRegistrationResult> {
    let entries: Vec<_> = scripts
        .iter()
        .map(|script| RegistrationEntry {
            name: script.name,
            bytecode: script.bytecode,
            signature: None,
            is_protocol: script.is_protocol,
            missing_dependencies: &script.missing_dependencies,
        })
        .collect();
    register_entries(vm, &entries)
}

pub(super) fn register_signed(
    vm: &ScriptVm,
    scripts: &[SignedScriptAssetRegistration<'_>],
) -> Vec<ScriptAssetRegistrationResult> {
    let entries: Vec<_> = scripts
        .iter()
        .map(|script| RegistrationEntry {
            name: script.name,
            bytecode: script.bytecode,
            signature: script.signature,
            is_protocol: script.is_protocol,
            missing_dependencies: &script.missing_dependencies,
        })
        .collect();
    register_entries(vm, &entries)
}

fn register_entries(
    vm: &ScriptVm,
    scripts: &[RegistrationEntry<'_>],
) -> Vec<ScriptAssetRegistrationResult> {
    let mut results: Vec<_> = scripts
        .iter()
        .map(|_| ScriptAssetRegistrationResult::default())
        .collect();
    let mut run = || -> Result<()> {
        vm.install_rive_globals()?;
        let dependencies = vm.lua.create_table();
        let mut lookup = nux_render_api::compact_hash_map::CompactStringHashMap::new();
        for (index, script) in scripts.iter().enumerate() {
            lookup.insert(script.name.to_owned(), index);
        }
        for script in scripts {
            let values = vm.lua.create_table();
            for dependency in script.missing_dependencies {
                values.raw_set(dependency.as_str(), true)?;
            }
            dependencies.raw_set(script.name, values)?;
        }
        let _scope = RegistrationScope {
            lua: vm.lua.clone(),
            previous: vm
                .lua
                .named_registry_value(DEPENDENCIES)
                .unwrap_or(Value::Nil),
        };
        vm.lua
            .set_named_registry_value(DEPENDENCIES, dependencies.clone())?;
        let mut pending = vec![false; scripts.len()];
        let mut unblocked_in_batch = vec![false; scripts.len()];
        let require_verified = vm.requires_verified_bytecode()?;
        for index in 0..scripts.len() {
            let Some(script) = scripts.get(index) else {
                continue;
            };
            if !matches!(vm.registered_module(script.name)?, Value::Nil) {
                if require_verified
                    && let Err(error) = vm.verify_module_trust_policy(
                        script.name,
                        script.bytecode,
                        script.signature,
                    )
                    && let Some(entry) = results.get_mut(index)
                {
                    entry.error = Some(vm.script_error(error));
                }
                continue;
            }
            attempt(
                vm,
                scripts,
                index,
                &mut results,
                &dependencies,
                &mut pending,
                &mut unblocked_in_batch,
            )?;
        }
        // Exactly one dependency-ordered retry pass. Ordinary script failures
        // do not acquire retries merely because another module made progress.
        let roots: Vec<_> = pending
            .iter()
            .enumerate()
            .filter_map(|(i, &is_pending)| is_pending.then_some(i))
            .collect();
        let order = dependency_order(&roots, |index| {
            let Some(script) = scripts.get(index) else {
                return Ok(Vec::new());
            };
            let deps: Table = dependencies.raw_get(script.name)?;
            deps.pairs::<String, bool>()
                .filter_map(|entry| match entry {
                    Ok((name, _)) => lookup.get(name.as_str()).copied().map(Ok),
                    Err(error) => Some(Err(error)),
                })
                .collect()
        })?;
        for index in order {
            let Some(script) = scripts.get(index) else {
                continue;
            };
            if results.get(index).is_none_or(|result| result.completed) {
                continue;
            }
            if !matches!(vm.registered_module(script.name)?, Value::Nil) {
                if require_verified
                    && let Err(error) = vm.verify_module_trust_policy(
                        script.name,
                        script.bytecode,
                        script.signature,
                    )
                    && let Some(entry) = results.get_mut(index)
                {
                    entry.error = Some(vm.script_error(error));
                }
                continue;
            }
            let deps: Table = dependencies.raw_get(script.name)?;
            // Retry when all recorded missing dependencies cleared OR when the
            // script's uncaught blocking dependency completed earlier in this
            // batch (even if optional `pcall(require, ...)` probes remain in `deps`).
            if deps.pairs::<String, bool>().next().is_some()
                && !unblocked_in_batch.get(index).copied().unwrap_or(false)
            {
                continue;
            }
            if let Some(flag) = unblocked_in_batch.get_mut(index) {
                *flag = false;
            }
            attempt(
                vm,
                scripts,
                index,
                &mut results,
                &dependencies,
                &mut pending,
                &mut unblocked_in_batch,
            )?;
        }
        for (script, result) in scripts.iter().zip(results.iter_mut()) {
            let deps: Table = dependencies.raw_get(script.name)?;
            result.missing_dependencies = deps
                .pairs::<String, bool>()
                .map(|value| value.map(|(name, _)| name))
                .collect::<Result<_>>()?;
        }
        Ok(())
    };
    if let Err(error) = run() {
        let error = vm.script_error(error);
        for result in &mut results {
            if !result.completed {
                result.blocking_dependency = None;
                result.error = Some(error.clone());
            }
        }
    }
    results
}

const CYCLE: &str = "cyclic script module dependency";

/// The order the retry pass visits pending scripts in: `roots` and the
/// scripts they require, each after what it requires; an error when those
/// requires contain a cycle.
///
/// Iterative, with an explicit stack: each script's dependencies are read
/// once per walk, so the work is linear in scripts plus dependencies.
///
/// For every input the earlier recursive `sort` accepted, the order is the
/// one it produced. Its rule: roots are taken from the end of `roots`
/// (descending script index); a script is placed after a depth-first walk
/// of its dependencies in their table order; and each time a script is
/// placed, the next root is started on top of the walk in progress (the
/// recursive version called itself after every placement). That
/// interleaving reported a cycle whenever a later root reached a script
/// still open in an earlier root's walk, although there was none (E1
/// inventory 4.2). On such a conflict the roots are walked again one after
/// the other, which stops only on a real cycle.
fn dependency_order(
    roots: &[usize],
    mut dependencies_of: impl FnMut(usize) -> Result<Vec<usize>>,
) -> Result<Vec<usize>> {
    let stop = match walk(roots, Interleave::OnPlacement, &mut dependencies_of) {
        Ok(order) => return Ok(order),
        Err(Stop::EarlierRoot) => match walk(roots, Interleave::Never, &mut dependencies_of) {
            Ok(order) => return Ok(order),
            Err(stop) => stop,
        },
        Err(stop) => stop,
    };
    Err(match stop {
        Stop::Lua(error) => error,
        Stop::Cycle | Stop::EarlierRoot => Error::runtime(CYCLE),
    })
}

/// Why a walk stopped before placing every script.
enum Stop {
    /// A script requires one that is open in the same root's walk: a cycle.
    Cycle,
    /// The next root, or a dependency, is open in an earlier root's walk.
    EarlierRoot,
    /// Reading a dependency table failed.
    Lua(Error),
}

/// When the next root starts.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Interleave {
    /// After every placement, on top of the walk in progress (the recursive
    /// version's order).
    OnPlacement,
    /// When the previous root's walk is finished.
    Never,
}

#[derive(Clone, Copy)]
enum Mark {
    /// On the stack, in the walk started from this root.
    Open {
        root: usize,
    },
    Placed,
}

/// A script on the stack and the dependencies it has not visited yet.
struct Frame {
    script: usize,
    root: usize,
    dependencies: std::vec::IntoIter<usize>,
}

fn walk(
    roots: &[usize],
    interleave: Interleave,
    dependencies_of: &mut impl FnMut(usize) -> Result<Vec<usize>>,
) -> std::result::Result<Vec<usize>, Stop> {
    let mut roots = roots.iter().rev().copied();
    let mut marks: HashMap<u64, u32> = HashMap::new();
    let mut mark_slots: Vec<Mark> = Vec::new();
    let mut stack: Vec<Frame> = Vec::new();
    let mut order = Vec::new();
    let mut open = |script: usize,
                    root: usize,
                    marks: &mut HashMap<u64, u32>,
                    mark_slots: &mut Vec<Mark>,
                    stack: &mut Vec<Frame>|
     -> std::result::Result<(), Stop> {
        let idx = mark_slots.len() as u32;
        mark_slots.push(Mark::Open { root });
        marks.insert(script as u64, idx);
        let dependencies = dependencies_of(script).map_err(Stop::Lua)?;
        stack.push(Frame {
            script,
            root,
            dependencies: dependencies.into_iter(),
        });
        Ok(())
    };
    loop {
        let Some(frame) = stack.last_mut() else {
            // Seed the next walk from the pending roots.
            let Some(root) = roots.next() else {
                return Ok(order);
            };
            if !marks.contains_key(&(root as u64)) {
                open(root, root, &mut marks, &mut mark_slots, &mut stack)?;
            }
            continue;
        };
        if let Some(dependency) = frame.dependencies.next() {
            let root = frame.root;
            match marks.get(&(dependency as u64)).and_then(|&i| mark_slots.get(i as usize)) {
                None => open(dependency, root, &mut marks, &mut mark_slots, &mut stack)?,
                Some(Mark::Placed) => {}
                Some(Mark::Open { root: open_in }) if *open_in == root => {
                    return Err(Stop::Cycle);
                }
                Some(Mark::Open { .. }) => return Err(Stop::EarlierRoot),
            }
            continue;
        }
        // Everything this script requires is placed: place it.
        let script = frame.script;
        stack.pop();
        if let Some(&idx) = marks.get(&(script as u64))
            && let Some(slot) = mark_slots.get_mut(idx as usize)
        {
            *slot = Mark::Placed;
        }
        order.push(script);
        if interleave == Interleave::OnPlacement
            && let Some(root) = roots.next()
        {
            match marks.get(&(root as u64)).and_then(|&i| mark_slots.get(i as usize)) {
                None => open(root, root, &mut marks, &mut mark_slots, &mut stack)?,
                Some(Mark::Placed) => {}
                Some(Mark::Open { .. }) => return Err(Stop::EarlierRoot),
            }
        }
    }
}

fn attempt(
    vm: &ScriptVm,
    scripts: &[RegistrationEntry<'_>],
    index: usize,
    results: &mut [ScriptAssetRegistrationResult],
    dependencies: &Table,
    pending: &mut [bool],
    unblocked_in_batch: &mut [bool],
) -> Result<()> {
    let Some(script) = scripts.get(index) else {
        return Ok(());
    };
    let registered = (|| -> Result<Option<RuntimeScriptProgram>> {
        let cached = vm.registered_module(script.name)?;
        let value = if matches!(cached, Value::Nil) {
            // Enforce the VM's BytecodeTrustPolicy (accepting verified signed
            // assets and rejecting unsigned/forged ones under RequireVerified).
            let chunk = vm.load_verified_module(script.name, script.bytecode, script.signature)?;
            vm.reset_execution_budget();
            let value: Value = vm.execute_module(script.name, chunk)?;
            if !script.is_protocol {
                vm.cache_registered_module(script.name, value.clone())?;
                super::lua_audio_processors::register_module(
                    &vm.lua,
                    script.name,
                    std::sync::Arc::from(script.bytecode),
                )?;
            }
            value
        } else {
            if vm.requires_verified_bytecode()? {
                vm.verify_module_trust_policy(script.name, script.bytecode, script.signature)?;
            }
            cached
        };
        Ok(if script.is_protocol {
            match value {
                Value::Function(generator) => Some(RuntimeScriptProgram::from_backend(
                    RegisteredProtocolProgram {
                        vm: vm.runtime_identity.clone(),
                        program: ScriptProgram { generator },
                    },
                )),
                _ => None, // Successful table return registers no generator ref.
            }
        } else {
            None
        })
    })();
    for (candidate, script) in scripts.iter().enumerate() {
        let deps: Table = dependencies.raw_get(script.name)?;
        if deps.pairs::<String, bool>().next().is_some()
            && let Some(flag) = pending.get_mut(candidate)
        {
            *flag = true;
        }
    }
    match registered {
        Ok(program) => {
            if let Some(entry) = results.get_mut(index) {
                entry.completed = true;
                entry.program = program;
                entry.blocking_dependency = None;
                entry.error = None;
            }
            for (candidate_index, candidate) in scripts.iter().enumerate() {
                let deps: Table = dependencies.raw_get(candidate.name)?;
                deps.raw_set(script.name, Value::Nil)?;
                if let Some(candidate_result) = results.get_mut(candidate_index)
                    && candidate_result.blocking_dependency.as_deref() == Some(script.name)
                {
                    candidate_result.blocking_dependency = None;
                    if let Some(flag) = unblocked_in_batch.get_mut(candidate_index) {
                        *flag = true;
                    }
                }
            }
            if let Some(flag) = pending.get_mut(index) {
                *flag = false;
            }
        }
        Err(error) => {
            let script_error = vm.script_error(error);
            let deps: Table = dependencies.raw_get(script.name)?;
            if let Some(entry) = results.get_mut(index) {
                entry.blocking_dependency = if script_error.resource_code().is_none() {
                    uncaught_blocking_dependency(script_error.message(), &deps)?
                } else {
                    None
                };
                entry.error = Some(script_error);
            }
        }
    }
    Ok(())
}

const MISSING_SCRIPT_ERROR_PREFIX: &str = "require could not find a script named ";

/// Extract the uncaught missing `require(...)` module name that actually halted
/// `attempt`. Verified against `deps` (populated only by `require_registered_module`)
/// so caught `pcall(require, ...)` probes followed by unrelated errors and forged
/// `error(...)` strings never masquerade as blocking dependencies.
fn uncaught_blocking_dependency(error_message: &str, deps: &Table) -> Result<Option<String>> {
    let head = error_message
        .split("\nstack traceback:")
        .next()
        .unwrap_or(error_message);
    let Some((_, rest)) = head.rsplit_once(MISSING_SCRIPT_ERROR_PREFIX) else {
        return Ok(None);
    };
    if matches!(deps.raw_get::<Value>(rest)?, Value::Boolean(true)) {
        return Ok(Some(rest.to_owned()));
    }
    // Support wrapped/annotated rethrows such as:
    //   `local ok, err = pcall(require, 'B'); if not ok then error(err .. ' (required by A)') end`
    // Match the longest recorded missing dependency in `deps` that prefixes
    // `rest` on a non-identifier boundary.
    let mut best: Option<String> = None;
    for entry in deps.pairs::<String, bool>() {
        let (dep, recorded) = entry?;
        if !recorded || dep.is_empty() {
            continue;
        }
        let Some(suffix) = rest.strip_prefix(dep.as_str()) else {
            continue;
        };
        let boundary_ok = suffix.chars().next().is_none_or(|ch| {
            !ch.is_alphanumeric() && ch != '_' && ch != '-' && ch != '/' && ch != '.'
        });
        if boundary_ok && best.as_ref().is_none_or(|cur| dep.len() > cur.len()) {
            best = Some(dep);
        }
    }
    Ok(best)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    /// The recursive `sort` this module had before lane E2a, on a plain
    /// graph: the oracle for the order of every input it accepted.
    fn recursive_sort(
        roots: &[usize],
        graph: &[Vec<usize>],
    ) -> std::result::Result<Vec<usize>, ()> {
        fn sort(
            index: usize,
            graph: &[Vec<usize>],
            remaining: &mut Vec<usize>,
            sorted: &mut Vec<usize>,
            visited: &mut BTreeSet<usize>,
            visiting: &mut BTreeSet<usize>,
        ) -> std::result::Result<(), ()> {
            if visited.contains(&index) {
                return Ok(());
            }
            if !visiting.insert(index) {
                return Err(());
            }
            for &dependency in &graph[index] {
                sort(dependency, graph, remaining, sorted, visited, visiting)?;
            }
            if !sorted.contains(&index) {
                sorted.push(index);
            }
            visiting.remove(&index);
            visited.insert(index);
            if let Some(next) = remaining.pop() {
                sort(next, graph, remaining, sorted, visited, visiting)?;
            }
            Ok(())
        }
        let mut remaining = roots.to_vec();
        let mut sorted = Vec::new();
        let (mut visited, mut visiting) = (BTreeSet::new(), BTreeSet::new());
        if let Some(next) = remaining.pop() {
            sort(
                next,
                graph,
                &mut remaining,
                &mut sorted,
                &mut visited,
                &mut visiting,
            )?;
        }
        Ok(sorted)
    }

    /// Whether a cycle is reachable from `roots` (coloring depth-first
    /// search, recursive; graphs here are small).
    fn has_reachable_cycle(roots: &[usize], graph: &[Vec<usize>]) -> bool {
        fn visit(node: usize, graph: &[Vec<usize>], color: &mut [u8]) -> bool {
            match color[node] {
                1 => return true,
                2 => return false,
                _ => {}
            }
            color[node] = 1;
            if graph[node].iter().any(|&next| visit(next, graph, color)) {
                return true;
            }
            color[node] = 2;
            false
        }
        let mut color = vec![0; graph.len()];
        roots.iter().any(|&root| visit(root, graph, &mut color))
    }

    fn reachable(roots: &[usize], graph: &[Vec<usize>]) -> BTreeSet<usize> {
        let mut seen = BTreeSet::new();
        let mut stack = roots.to_vec();
        while let Some(node) = stack.pop() {
            if seen.insert(node) {
                stack.extend(&graph[node]);
            }
        }
        seen
    }

    fn order(roots: &[usize], graph: &[Vec<usize>]) -> Result<Vec<usize>> {
        dependency_order(roots, |index| Ok(graph[index].clone()))
    }

    fn assert_topological(order: &[usize], roots: &[usize], graph: &[Vec<usize>]) {
        let placed: BTreeMap<usize, usize> = order
            .iter()
            .enumerate()
            .map(|(at, &node)| (node, at))
            .collect();
        assert_eq!(placed.len(), order.len(), "placed once: {order:?}");
        assert_eq!(
            placed.keys().copied().collect::<BTreeSet<_>>(),
            reachable(roots, graph),
            "{order:?}"
        );
        for (&node, &at) in &placed {
            for dependency in &graph[node] {
                assert!(
                    placed[dependency] < at,
                    "{dependency} before {node}: {order:?}"
                );
            }
        }
    }

    struct XorShift(u64);
    impl XorShift {
        fn next(&mut self, bound: usize) -> usize {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 % bound as u64) as usize
        }
    }

    /// A random graph on `nodes` scripts; acyclic when every edge goes from
    /// a script to one of a lower rank in a random ranking.
    fn random_graph(
        rng: &mut XorShift,
        nodes: usize,
        acyclic: bool,
    ) -> (Vec<usize>, Vec<Vec<usize>>) {
        let mut rank: Vec<usize> = (0..nodes).collect();
        for at in (1..nodes).rev() {
            rank.swap(at, rng.next(at + 1));
        }
        let mut graph = vec![Vec::new(); nodes];
        for (node, edges) in graph.iter_mut().enumerate() {
            for _ in 0..rng.next(4) {
                let target = rng.next(nodes);
                if target != node
                    && (!acyclic || rank[target] < rank[node])
                    && !edges.contains(&target)
                {
                    edges.push(target);
                }
            }
        }
        let roots = (0..nodes).filter(|_| rng.next(3) != 0).collect();
        (roots, graph)
    }

    /// E1 4.2's minimal input as a graph: scripts [Y, X, P] pending after
    /// the first pass (C registered), X requires Y, P requires X.
    #[test]
    fn the_minimal_false_cycle_orders_dependencies_first() {
        let graph = vec![vec![], vec![0], vec![1]];
        assert!(
            recursive_sort(&[0, 1, 2], &graph).is_err(),
            "the old sort's false cycle"
        );
        assert_eq!(order(&[0, 1, 2], &graph).unwrap(), vec![0, 1, 2]);
    }

    #[test]
    fn a_real_cycle_is_still_reported_with_the_same_text() {
        let graph = vec![vec![1], vec![0]];
        let error = order(&[0, 1], &graph).unwrap_err();
        assert_eq!(
            error.to_string(),
            "runtime error: cyclic script module dependency"
        );
        let self_loop = vec![vec![0]];
        assert!(order(&[0], &self_loop).is_err());
    }

    /// Seeded property test: on random graphs the order matches the old
    /// recursive sort wherever that sort succeeded, is a topological order
    /// of exactly the scripts reachable from the roots, and a cycle is
    /// reported exactly when one is reachable.
    #[test]
    fn matches_the_old_order_and_a_reference_sort_on_random_graphs() {
        let mut rng = XorShift(0x5eed_e2a0_0000_0001);
        let (mut acyclic_runs, mut false_cycles_fixed, mut cycles) = (0, 0, 0);
        for round in 0..20_000 {
            let nodes = 1 + rng.next(12);
            let acyclic = round % 4 != 0;
            let (roots, graph) = random_graph(&mut rng, nodes, acyclic);
            let cyclic = has_reachable_cycle(&roots, &graph);
            let ours = order(&roots, &graph);
            match (&ours, recursive_sort(&roots, &graph)) {
                (Ok(order), Ok(old)) => assert_eq!(order, &old, "{roots:?} {graph:?}"),
                (Ok(_), Err(())) => false_cycles_fixed += 1,
                (Err(_), _) => {}
            }
            match ours {
                Ok(order) => {
                    assert!(!cyclic, "missed a cycle: {roots:?} {graph:?}");
                    assert_topological(&order, &roots, &graph);
                    acyclic_runs += 1;
                }
                Err(error) => {
                    assert!(cyclic, "false cycle: {roots:?} {graph:?}");
                    assert_eq!(
                        error.to_string(),
                        "runtime error: cyclic script module dependency"
                    );
                    cycles += 1;
                }
            }
        }
        assert!(false_cycles_fixed > 0 && cycles > 0 && acyclic_runs > 10_000);
        eprintln!(
            "dependency_order: {acyclic_runs} ordered, {cycles} real cycles, \
             {false_cycles_fixed} false cycles of the old sort now ordered"
        );
    }

    /// Linear: a chain of 200,000 scripts and a wide fan-out need no
    /// recursion and finish at once.
    #[test]
    fn a_long_chain_needs_no_recursion() {
        let count = 200_000;
        let chain: Vec<Vec<usize>> = (0..count)
            .map(|node| if node == 0 { vec![] } else { vec![node - 1] })
            .collect();
        let roots: Vec<usize> = (0..count).collect();
        let order = order(&roots, &chain).unwrap();
        assert_eq!(order, roots);
    }
}
