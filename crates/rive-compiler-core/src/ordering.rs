use std::collections::{BTreeSet, HashMap};

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::RuntimeObjectRecord;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DependencyReason {
    ParentChild,
    ImportContext,
    DataBindTarget,
    ExplicitReference,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ObjectDependency {
    pub target_key: String,
    pub reason: DependencyReason,
}

#[derive(Debug, Clone, PartialEq)]
pub struct OrderableRuntimeObject {
    pub object_key: String,
    pub stable_sort_key: String,
    pub record: RuntimeObjectRecord,
    pub dependencies: Vec<ObjectDependency>,
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum ObjectOrderingError {
    #[error("duplicate object key '{object_key}'")]
    DuplicateObjectKey { object_key: String },
    #[error("duplicate stable sort key '{stable_sort_key}'")]
    DuplicateStableSortKey { stable_sort_key: String },
    #[error(
        "missing dependency '{dependency_key}' for object '{object_key}' (reason: {reason:?})"
    )]
    MissingDependency {
        object_key: String,
        dependency_key: String,
        reason: DependencyReason,
    },
    #[error("ordering graph cycle detected involving objects: {object_keys:?}")]
    CycleDetected { object_keys: Vec<String> },
}

pub fn order_runtime_objects(
    objects: &[OrderableRuntimeObject],
) -> Result<Vec<OrderableRuntimeObject>, ObjectOrderingError> {
    if objects.is_empty() {
        return Ok(Vec::new());
    }

    let mut key_to_index: HashMap<&str, usize> = HashMap::new();
    let mut stable_sort_keys = BTreeSet::new();
    for (index, object) in objects.iter().enumerate() {
        if key_to_index
            .insert(object.object_key.as_str(), index)
            .is_some()
        {
            return Err(ObjectOrderingError::DuplicateObjectKey {
                object_key: object.object_key.clone(),
            });
        }
        if !stable_sort_keys.insert(object.stable_sort_key.clone()) {
            return Err(ObjectOrderingError::DuplicateStableSortKey {
                stable_sort_key: object.stable_sort_key.clone(),
            });
        }
    }

    let mut indegrees = vec![0usize; objects.len()];
    let mut edges: Vec<Vec<(usize, DependencyReason)>> = vec![Vec::new(); objects.len()];

    for (dependent_index, object) in objects.iter().enumerate() {
        for dependency in &object.dependencies {
            let Some(&dependency_index) = key_to_index.get(dependency.target_key.as_str()) else {
                return Err(ObjectOrderingError::MissingDependency {
                    object_key: object.object_key.clone(),
                    dependency_key: dependency.target_key.clone(),
                    reason: dependency.reason,
                });
            };

            edges[dependency_index].push((dependent_index, dependency.reason));
            indegrees[dependent_index] += 1;
        }
    }

    let mut ready: BTreeSet<(String, usize)> = BTreeSet::new();
    for (index, object) in objects.iter().enumerate() {
        if indegrees[index] == 0 {
            ready.insert((object.stable_sort_key.clone(), index));
        }
    }

    let mut sorted = Vec::with_capacity(objects.len());
    while let Some((_, index)) = ready.pop_first() {
        let mut immediate = vec![index];
        while let Some(index) = immediate.pop() {
            let object = objects[index].clone();
            sorted.push(object);

            let mut target_data_binds: Vec<(String, usize)> = Vec::new();
            for (dependent_index, reason) in &edges[index] {
                indegrees[*dependent_index] -= 1;
                if indegrees[*dependent_index] == 0 {
                    if *reason == DependencyReason::DataBindTarget {
                        target_data_binds.push((
                            objects[*dependent_index].stable_sort_key.clone(),
                            *dependent_index,
                        ));
                    } else {
                        ready.insert((
                            objects[*dependent_index].stable_sort_key.clone(),
                            *dependent_index,
                        ));
                    }
                }
            }

            target_data_binds.sort();
            for (_, data_bind_index) in target_data_binds.into_iter().rev() {
                immediate.push(data_bind_index);
            }
        }
    }

    if sorted.len() != objects.len() {
        let cycle_member_indices = find_cycle_member_indices(&edges, &indegrees);
        let mut blocked_keys: Vec<String> = if cycle_member_indices.is_empty() {
            objects
                .iter()
                .enumerate()
                .filter_map(|(index, object)| {
                    if indegrees[index] > 0 {
                        Some(object.object_key.clone())
                    } else {
                        None
                    }
                })
                .collect()
        } else {
            cycle_member_indices
                .into_iter()
                .map(|index| objects[index].object_key.clone())
                .collect()
        };
        blocked_keys.sort();
        return Err(ObjectOrderingError::CycleDetected {
            object_keys: blocked_keys,
        });
    }

    Ok(sorted)
}

fn find_cycle_member_indices(
    edges: &[Vec<(usize, DependencyReason)>],
    indegrees: &[usize],
) -> BTreeSet<usize> {
    let mut is_remaining = vec![false; indegrees.len()];
    for (index, indegree) in indegrees.iter().enumerate() {
        if *indegree > 0 {
            is_remaining[index] = true;
        }
    }

    let mut cycle_members = BTreeSet::new();
    let mut index_counter = 0usize;
    let mut indices = vec![None; edges.len()];
    let mut lowlink = vec![0usize; edges.len()];
    let mut stack = Vec::new();
    let mut on_stack = vec![false; edges.len()];

    for (index, is_node_remaining) in is_remaining.iter().enumerate() {
        if *is_node_remaining && indices[index].is_none() {
            strong_connect(
                index,
                edges,
                &is_remaining,
                &mut index_counter,
                &mut indices,
                &mut lowlink,
                &mut stack,
                &mut on_stack,
                &mut cycle_members,
            );
        }
    }

    cycle_members
}

fn strong_connect(
    node_index: usize,
    edges: &[Vec<(usize, DependencyReason)>],
    is_remaining: &[bool],
    index_counter: &mut usize,
    indices: &mut [Option<usize>],
    lowlink: &mut [usize],
    stack: &mut Vec<usize>,
    on_stack: &mut [bool],
    cycle_members: &mut BTreeSet<usize>,
) {
    let current_index = *index_counter;
    *index_counter += 1;
    indices[node_index] = Some(current_index);
    lowlink[node_index] = current_index;
    stack.push(node_index);
    on_stack[node_index] = true;

    for &(edge_target, _) in &edges[node_index] {
        if !is_remaining[edge_target] {
            continue;
        }

        if indices[edge_target].is_none() {
            strong_connect(
                edge_target,
                edges,
                is_remaining,
                index_counter,
                indices,
                lowlink,
                stack,
                on_stack,
                cycle_members,
            );
            lowlink[node_index] = lowlink[node_index].min(lowlink[edge_target]);
        } else if on_stack[edge_target] {
            let target_index =
                indices[edge_target].expect("index must exist when node is on stack");
            lowlink[node_index] = lowlink[node_index].min(target_index);
        }
    }

    let node_discovery = indices[node_index].expect("node must have a discovery index");
    if lowlink[node_index] == node_discovery {
        let mut component = Vec::new();
        while let Some(member_index) = stack.pop() {
            on_stack[member_index] = false;
            component.push(member_index);
            if member_index == node_index {
                break;
            }
        }

        let has_cycle = if component.len() > 1 {
            true
        } else {
            let only = component[0];
            edges[only]
                .iter()
                .any(|(edge_target, _)| *edge_target == only)
        };

        if has_cycle {
            for member_index in component {
                cycle_members.insert(member_index);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::{RuntimeProperty, RuntimePropertyValue};

    use super::*;

    fn object(type_key: u16, object_key: &str, stable_sort_key: &str) -> OrderableRuntimeObject {
        OrderableRuntimeObject {
            object_key: object_key.to_string(),
            stable_sort_key: stable_sort_key.to_string(),
            record: RuntimeObjectRecord {
                type_key,
                properties: vec![RuntimeProperty {
                    key: 1,
                    value: RuntimePropertyValue::Uint(u32::from(type_key)),
                }],
            },
            dependencies: Vec::new(),
        }
    }

    #[test]
    fn orders_parent_before_child_dependency() {
        let parent = object(23, "backboard", "000_backboard");
        let mut child = object(1, "artboard", "001_artboard");
        child.dependencies.push(ObjectDependency {
            target_key: "backboard".to_string(),
            reason: DependencyReason::ParentChild,
        });

        let sorted = order_runtime_objects(&[child.clone(), parent.clone()]).expect("should sort");
        let ordered_keys: Vec<String> = sorted.iter().map(|it| it.object_key.clone()).collect();
        assert_eq!(ordered_keys, vec!["backboard", "artboard"]);
    }

    #[test]
    fn sorts_independent_objects_by_stable_key() {
        let low = object(2, "b", "001_b");
        let high = object(1, "a", "000_a");

        let sorted = order_runtime_objects(&[low, high]).expect("should sort");
        let ordered_keys: Vec<String> = sorted.iter().map(|it| it.object_key.clone()).collect();
        assert_eq!(ordered_keys, vec!["a", "b"]);
    }

    #[test]
    fn errors_on_missing_dependency() {
        let mut artboard = object(1, "artboard", "001_artboard");
        artboard.dependencies.push(ObjectDependency {
            target_key: "missing_backboard".to_string(),
            reason: DependencyReason::ImportContext,
        });

        let err = order_runtime_objects(&[artboard]).expect_err("missing dependency should fail");
        assert_eq!(
            err,
            ObjectOrderingError::MissingDependency {
                object_key: "artboard".to_string(),
                dependency_key: "missing_backboard".to_string(),
                reason: DependencyReason::ImportContext
            }
        );
    }

    #[test]
    fn errors_on_cycle_and_reports_involved_nodes() {
        let mut first = object(1, "first", "000_first");
        first.dependencies.push(ObjectDependency {
            target_key: "second".to_string(),
            reason: DependencyReason::ExplicitReference,
        });

        let mut second = object(2, "second", "001_second");
        second.dependencies.push(ObjectDependency {
            target_key: "first".to_string(),
            reason: DependencyReason::ExplicitReference,
        });

        let err = order_runtime_objects(&[first, second]).expect_err("cycle should fail");
        assert_eq!(
            err,
            ObjectOrderingError::CycleDetected {
                object_keys: vec!["first".to_string(), "second".to_string()]
            }
        );
    }

    #[test]
    fn cycle_error_excludes_acyclic_nodes_depending_on_cycle() {
        let mut first = object(1, "first", "000_first");
        first.dependencies.push(ObjectDependency {
            target_key: "second".to_string(),
            reason: DependencyReason::ExplicitReference,
        });

        let mut second = object(2, "second", "001_second");
        second.dependencies.push(ObjectDependency {
            target_key: "first".to_string(),
            reason: DependencyReason::ExplicitReference,
        });

        let mut dependent = object(3, "dependent", "002_dependent");
        dependent.dependencies.push(ObjectDependency {
            target_key: "first".to_string(),
            reason: DependencyReason::ExplicitReference,
        });

        let err = order_runtime_objects(&[first, second, dependent]).expect_err("cycle expected");
        assert_eq!(
            err,
            ObjectOrderingError::CycleDetected {
                object_keys: vec!["first".to_string(), "second".to_string()]
            }
        );
    }

    #[test]
    fn rejects_duplicate_identity_keys() {
        let first = object(1, "duplicate", "000_a");
        let second = object(2, "duplicate", "001_b");

        let err = order_runtime_objects(&[first, second]).expect_err("duplicate should fail");
        assert_eq!(
            err,
            ObjectOrderingError::DuplicateObjectKey {
                object_key: "duplicate".to_string()
            }
        );
    }

    #[test]
    fn rejects_duplicate_stable_sort_keys() {
        let first = object(1, "first", "000_same");
        let second = object(2, "second", "000_same");

        let err = order_runtime_objects(&[first, second]).expect_err("duplicate should fail");
        assert_eq!(
            err,
            ObjectOrderingError::DuplicateStableSortKey {
                stable_sort_key: "000_same".to_string()
            }
        );
    }

    #[test]
    fn handles_data_bind_target_dependencies() {
        let target = object(1, "target", "000_target");

        let mut data_bind = object(99, "data_bind", "001_data_bind");
        data_bind.dependencies.push(ObjectDependency {
            target_key: "target".to_string(),
            reason: DependencyReason::DataBindTarget,
        });

        let sorted = order_runtime_objects(&[data_bind, target]).expect("should sort");
        let ordered_keys: Vec<String> = sorted.iter().map(|it| it.object_key.clone()).collect();
        assert_eq!(ordered_keys, vec!["target", "data_bind"]);
    }

    #[test]
    fn keeps_data_bind_target_dependencies_adjacent_to_their_target() {
        let target = object(1, "target", "000_target");
        let sibling = object(2, "sibling", "001_sibling");

        let mut data_bind = object(99, "data_bind", "999_data_bind");
        data_bind.dependencies.push(ObjectDependency {
            target_key: "target".to_string(),
            reason: DependencyReason::DataBindTarget,
        });

        let sorted = order_runtime_objects(&[data_bind, sibling, target]).expect("should sort");
        let ordered_keys: Vec<String> = sorted.iter().map(|it| it.object_key.clone()).collect();
        assert_eq!(ordered_keys, vec!["target", "data_bind", "sibling"]);
    }
}
