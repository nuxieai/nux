#[allow(non_snake_case)]
pub fn isAnalysisFlagExperimental(flag: &str) -> bool {
    const K_LIST: &[&str] = &[
        "LuauInstantiateInSubtyping",
        "LuauFixIndexerSubtypingOrdering",
        "LuauSolverV2",
        "UseNewLuauTypeSolverDefaultEnabled",
    ];

    K_LIST.contains(&flag)
}
