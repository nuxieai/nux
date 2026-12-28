//! The stand-in engine: plain data that a step's effects fill, kept apart
//! from the machine so it can check what the machine writes.
//!
//! For each presented instance, in the order it was presented, the engine
//! keeps a tree of nodes named by path (the presented instance's own node
//! has the empty path): each node's properties and inputs as last written,
//! the arm showing in each region, the rows mounted in each region in
//! order, and a small piece of engine-held state a script can set (it
//! stands for a scroll position or typed text). It also keeps a log of the
//! triggers fired. A `present` adds an instance, a `pop` removes one, a
//! `dismiss` removes all, and a `scene` applies its writes one at a time.
//!
//! **What makes sense.** The engine checks each write against its own tree,
//! which is the independent check on step 11, and refuses one that makes
//! no sense: a `scene` for an instance it does not show (one that left in
//! the latest change of the stack it still keeps, below); a write under a
//! row that is not mounted; a hide of an arm that is not showing; a show
//! in a region with an arm already showing; a reset of an arm that is
//! showing; a remove or move of a row not mounted, a mount of one already
//! there, a move past the end; and a property, input or trigger written to
//! an instance that is not live (every step of its path an arm showing, a
//! row mounted or a use). A use's instance is there for as long as the one
//! above it is: nothing shows or hides it, so the engine is told which
//! regions are uses ([`Engine::with_uses`]). A node under an arm is there whether or not the arm shows,
//! so the structure under an arm can be set up before the arm is shown, as
//! the batch's order (structure, then the show) has it. A reset removes
//! every node under the arm, its engine-held state included; a hide alone
//! keeps them; a remove removes the row's nodes.
//!
//! **Made objects.** Each instance's objects made by command, by id, each
//! in the node its write names and under its parent: a holder the file
//! holds, or one made before. The engine refuses an id given before in the
//! presented instance, or not above every id given there so far; a parent
//! or a sibling to come after that is not made in that node; a sibling
//! under another parent; a set or a drop of an object not made there; a
//! create or a set in an instance that is not live. A drop takes the
//! object and everything made under it, in a node under a hidden arm too.
//! A remove of a row takes everything made in it and under it; a reset
//! takes what was made in the rows under the arm and keeps what was made
//! in the arm's own node and in the arm and use nodes under it, as the
//! engine returns a hosted artboard in place.
//!
//! **A carried instance.** A `move` step that carries one living instance
//! between two uses moves the nodes at and under the use it came from, and
//! the objects made in them with their ids, to the use it went into, in
//! place of what that one held, and the use it
//! came from holds nothing, as a use the engine gives a fresh instance
//! ([`Engine::carry`]). The use it came from may be on a page that left in
//! the latest change of the stack: the engine keeps those pages' trees
//! until the next change, as a host keeps a leaving row until it has left,
//! and applies to one the `scene` the step it left writes for it (whether
//! the platform's controls are placed over it, now they are not).
//!
//! **What a host does with a view it does not hold.** A step works an
//! instance it has no view of out from nothing and writes it whole, as if
//! the engine showed nothing of it yet; so the host keeps an instance's
//! tree only while the view holds that instance ([`Engine::follow`]), and
//! starts it again otherwise (on the server, whose view is empty, and when
//! a record comes back to the client).

use nux_machine::{CommandValue, Effect, Instance, Key, ObjectRef, Step, View, Write};
use primer_plan::{ObjectId, RegionId, RegionKind, RowId, StrId, Tables, Value};

/// One node of an instance's tree.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Node {
    pub properties: Vec<(ObjectId, StrId, Value)>,
    pub inputs: Vec<(ObjectId, StrId, Value)>,
    pub showing: Vec<(RegionId, u32)>,
    pub rows: Vec<(RegionId, Vec<Value>)>,
    pub held: Option<Value>,
}

/// One object made by command: the node it is in, its id, its parent
/// when that is made too (`None` for a holder the file holds), and each
/// engine property last written to it by [`Write::SetId`].
#[derive(Clone, Debug, PartialEq)]
pub struct Made {
    pub at: Vec<Step>,
    pub id: u64,
    pub parent: Option<u64>,
    pub properties: Vec<(u16, CommandValue)>,
}

/// One presented instance's tree: each node by its path, the presented
/// instance's own first.
#[derive(Clone, Debug, PartialEq)]
pub struct Scene {
    pub nodes: Vec<(Vec<Step>, Node)>,
    /// The plan's use regions.
    pub uses: Vec<RegionId>,
    /// The objects made by command and still there, in the order made.
    pub made: Vec<Made>,
    /// The greatest id given so far.
    pub given: u64,
}

impl Default for Scene {
    fn default() -> Scene {
        Scene {
            nodes: vec![(Vec::new(), Node::default())],
            uses: Vec::new(),
            made: Vec::new(),
            given: 0,
        }
    }
}

/// A trigger fired: the instance, the path, the object and the trigger.
pub type Fired = (Instance, Vec<Step>, ObjectId, StrId);

/// The stand-in engine (the module note).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Engine {
    pub instances: Vec<(Instance, Scene)>,
    /// The instances that left in the latest change of the stack, as they
    /// left (the module note).
    pub left: Vec<(Instance, Scene)>,
    pub fired: Vec<Fired>,
    /// The plan's use regions, which every scene is told.
    pub uses: Vec<RegionId>,
}

fn starts_with(path: &[Step], prefix: &[Step]) -> bool {
    path.len() >= prefix.len() && path.iter().zip(prefix).all(|(a, b)| a == b)
}

fn show_path(path: &[Step]) -> String {
    let steps: Vec<String> = path
        .iter()
        .map(|step| match &step.key {
            Key::Arm(arm) => format!("r{}:arm{arm}", step.region.0),
            Key::Row(key) => format!("r{}:{key:?}", step.region.0),
        })
        .collect();
    format!("[{}]", steps.join("/"))
}

impl Scene {
    fn node(&self, path: &[Step]) -> Option<&Node> {
        self.nodes.iter().find(|(at, _)| at.as_slice() == path).map(|(_, node)| node)
    }

    // The place is found or just made, so indexing it cannot miss.
    #[allow(clippy::indexing_slicing)]
    fn node_mut(&mut self, path: &[Step]) -> &mut Node {
        let at = match self.nodes.iter().position(|(at, _)| at.as_slice() == path) {
            Some(at) => at,
            None => {
                self.nodes.push((path.to_vec(), Node::default()));
                self.nodes.len().saturating_sub(1)
            }
        };
        &mut self.nodes[at].1
    }

    fn rows(&self, path: &[Step], region: RegionId) -> &[Value] {
        self.node(path)
            .and_then(|node| node.rows.iter().find(|(r, _)| *r == region))
            .map_or(&[], |(_, keys)| keys.as_slice())
    }

    fn showing(&self, path: &[Step], region: RegionId) -> Option<u32> {
        self.node(path)?.showing.iter().find(|(r, _)| *r == region).map(|(_, arm)| *arm)
    }

    /// Whether the node a path names is there: every row step a row
    /// mounted (a node under an arm is there whether or not it shows).
    fn there(&self, path: &[Step]) -> bool {
        (0..path.len()).all(|i| match path.get(i) {
            Some(Step { region, key: Key::Row(key) }) => {
                self.rows(path.get(..i).unwrap_or(&[]), *region).contains(key)
            }
            Some(Step { key: Key::Arm(_), .. }) => true,
            None => false,
        })
    }

    /// Whether the instance a path names is live: every step an arm
    /// showing, a row mounted or a use.
    fn live(&self, path: &[Step]) -> bool {
        (0..path.len()).all(|i| {
            let above = path.get(..i).unwrap_or(&[]);
            match path.get(i) {
                Some(Step { region, key: Key::Row(key) }) => self.rows(above, *region).contains(key),
                Some(Step { region, key: Key::Arm(0) }) if self.uses.contains(region) => true,
                Some(Step { region, key: Key::Arm(arm) }) => self.showing(above, *region) == Some(*arm),
                None => false,
            }
        })
    }

    /// Remove every node at or under `prefix`, and what was made in them.
    fn remove_under(&mut self, prefix: &[Step]) {
        self.nodes.retain(|(at, _)| !starts_with(at, prefix));
        self.made.retain(|made| !starts_with(&made.at, prefix));
    }

    /// Reset every node at or under `prefix`: each loses what it holds and
    /// the rows under it go, with what was made in them, as the engine
    /// makes a list's rows again; what was made in an arm's or a use's node
    /// stays, as the engine returns a hosted artboard in place with what was
    /// made in it.
    fn reset_under(&mut self, prefix: &[Step]) {
        self.nodes.retain(|(at, _)| !starts_with(at, prefix));
        self.made.retain(|made| {
            !starts_with(&made.at, prefix) || made.at.get(prefix.len()..).unwrap_or(&[]).iter().all(|step| matches!(step.key, Key::Arm(_)))
        });
    }

    /// The object made in the node at `at` with this id.
    fn made_at(&self, at: &[Step], id: u64) -> Option<&Made> {
        self.made.iter().find(|made| made.id == id && made.at.as_slice() == at)
    }

    /// Make, set or drop by command, or say why it makes no sense.
    fn command(&mut self, write: &Write) -> Result<(), String> {
        let at = write.at();
        // A drop or end reaches an occurrence an ended instance left behind under
        // a hidden arm; a create, set, play or bind needs a live one.
        if !matches!(write, Write::Drop { .. } | Write::End { .. }) && !self.live(at) {
            return Err(format!("{write:?}: the instance is not showing"));
        }
        match write {
            Write::Create { id, parent, after, .. } => {
                if *id == 0 || *id <= self.given {
                    return Err(format!("{write:?}: id {id} is not above every id given ({})", self.given));
                }
                let parent = match parent {
                    None | Some(ObjectRef::File(_)) => None,
                    Some(ObjectRef::Id(parent)) => {
                        if self.made_at(at, *parent).is_none() {
                            return Err(format!("{write:?}: its parent {parent} is not made here"));
                        }
                        Some(*parent)
                    }
                };
                if let Some(ObjectRef::Id(after)) = after {
                    match self.made_at(at, *after) {
                        None => return Err(format!("{write:?}: the sibling {after} it comes after is not made here")),
                        Some(sibling) if sibling.parent != parent => return Err(format!("{write:?}: {after} is under another parent")),
                        Some(_) => {}
                    }
                }
                self.given = *id;
                self.made.push(Made { at: at.to_vec(), id: *id, parent, properties: Vec::new() });
            }
            Write::SetId { id, property, value, .. } => {
                let Some(made) = self.made.iter_mut().find(|made| made.id == *id && made.at.as_slice() == at) else {
                    return Err(format!("{write:?}: {id} is not made here"));
                };
                match made.properties.iter_mut().find(|(key, _)| key == property) {
                    Some((_, held)) => *held = value.clone(),
                    None => made.properties.push((*property, value.clone())),
                }
            }
            Write::Drop { id, exit, .. } => {
                if self.made_at(at, *id).is_none() {
                    return Err(format!("{write:?}: {id} is not made here"));
                }
                if let Some(exit) = exit {
                    if self.made_at(at, exit.definition).is_none() {
                        return Err(format!("{write:?}: exit definition {} is not made here", exit.definition));
                    }
                    for target in &exit.targets {
                        if self.made_at(at, *target).is_none() {
                            return Err(format!("{write:?}: exit target {target} is not made here"));
                        }
                    }
                }
                // The object and everything made under it: each comes after
                // its parent, so one pass in order finds them all.
                let mut gone = vec![*id];
                for made in &self.made {
                    if made.at.as_slice() == at && made.parent.is_some_and(|parent| gone.contains(&parent)) {
                        gone.push(made.id);
                    }
                }
                self.made.retain(|made| made.at.as_slice() != at || !gone.contains(&made.id));
            }
            Write::Play { motion, .. } | Write::PlayFollow { motion, .. } => {
                if *motion == 0 || *motion <= self.given {
                    return Err(format!("{write:?}: motion id {motion} is not above every id given ({})", self.given));
                }
                self.given = *motion;
            }
            Write::Bind { .. }
            | Write::BindSource { .. }
            | Write::MotionInput { .. }
            | Write::MotionFire { .. }
            | Write::End { .. } => {}
            Write::MoveId { id, parent, after, .. } => {
                if self.made_at(at, *id).is_none() {
                    return Err(format!("{write:?}: {id} is not made here"));
                }
                let parent = match parent {
                    ObjectRef::File(_) => None,
                    ObjectRef::Id(parent) => {
                        if self.made_at(at, *parent).is_none() {
                            return Err(format!("{write:?}: its parent {parent} is not made here"));
                        }
                        Some(*parent)
                    }
                };
                if let Some(ObjectRef::Id(after)) = after {
                    match self.made_at(at, *after) {
                        None => return Err(format!("{write:?}: the sibling {after} it comes after is not made here")),
                        Some(sibling) if sibling.parent != parent => return Err(format!("{write:?}: {after} is under another parent")),
                        Some(_) => {}
                    }
                }
                if let Some(made) = self.made.iter_mut().find(|made| made.id == *id && made.at.as_slice() == at) {
                    made.parent = parent;
                }
            }
            Write::Sleep { root, .. } => {
                if let ObjectRef::Id(id) = root
                    && self.made_at(at, *id).is_none()
                {
                    return Err(format!("{write:?}: {id} is not made here"));
                }
            }
            _ => return Err(format!("{write:?}: not a command")),
        }
        Ok(())
    }

    /// Apply one write, or say why it makes no sense.
    fn apply(&mut self, write: &Write) -> Result<Option<(Vec<Step>, ObjectId, StrId)>, String> {
        let at = write.at();
        if !self.there(at) {
            return Err(format!("{write:?}: no instance at {}", show_path(at)));
        }
        let under = |region: RegionId, key: Key| {
            let mut path = at.to_vec();
            path.push(Step { region, key });
            path
        };
        match write {
            Write::Hide { region, arm, .. } => {
                let node = self.node_mut(at);
                let Some(place) = node.showing.iter().position(|held| *held == (*region, *arm)) else {
                    return Err(format!("{write:?}: the arm is not showing"));
                };
                node.showing.remove(place);
            }
            Write::Show { region, arm, .. } => {
                let node = self.node_mut(at);
                if node.showing.iter().any(|(r, _)| r == region) {
                    return Err(format!("{write:?}: an arm is already showing"));
                }
                node.showing.push((*region, *arm));
            }
            Write::Reset { region, arm, .. } => {
                if self.showing(at, *region) == Some(*arm) {
                    return Err(format!("{write:?}: the arm is showing"));
                }
                self.reset_under(&under(*region, Key::Arm(*arm)));
            }
            Write::Remove { region, key, .. } => {
                let node = self.node_mut(at);
                let keys = node.rows.iter_mut().find(|(r, _)| r == region).map(|(_, keys)| keys);
                let Some(keys) = keys else {
                    return Err(format!("{write:?}: no row is mounted"));
                };
                let Some(place) = keys.iter().position(|held| held == key) else {
                    return Err(format!("{write:?}: the row is not mounted"));
                };
                keys.remove(place);
                self.remove_under(&under(*region, Key::Row(key.clone())));
            }
            Write::Mount { region, key, .. } => {
                let node = self.node_mut(at);
                let keys = match node.rows.iter().position(|(r, _)| r == region) {
                    Some(place) => node.rows.get_mut(place).map(|(_, keys)| keys),
                    None => {
                        node.rows.push((*region, Vec::new()));
                        node.rows.last_mut().map(|(_, keys)| keys)
                    }
                };
                let Some(keys) = keys else {
                    return Err(format!("{write:?}: no rows"));
                };
                if keys.contains(key) {
                    return Err(format!("{write:?}: the row is already mounted"));
                }
                keys.push(key.clone());
            }
            Write::Move { region, key, to, .. } => {
                let node = self.node_mut(at);
                let keys = node.rows.iter_mut().find(|(r, _)| r == region).map(|(_, keys)| keys);
                let Some(keys) = keys else {
                    return Err(format!("{write:?}: no row is mounted"));
                };
                let Some(place) = keys.iter().position(|held| held == key) else {
                    return Err(format!("{write:?}: the row is not mounted"));
                };
                let to = *to as usize;
                if to >= keys.len() {
                    return Err(format!("{write:?}: past the end of {} rows", keys.len()));
                }
                let row = keys.remove(place);
                keys.insert(to, row);
            }
            Write::Set { object, key, value, .. } => {
                if !self.live(at) {
                    return Err(format!("{write:?}: the instance is not showing"));
                }
                upsert(&mut self.node_mut(at).properties, *object, *key, value);
            }
            Write::Input { object, input, value, .. } => {
                if !self.live(at) {
                    return Err(format!("{write:?}: the instance is not showing"));
                }
                upsert(&mut self.node_mut(at).inputs, *object, *input, value);
            }
            Write::Fire { object, trigger, .. } => {
                if !self.live(at) {
                    return Err(format!("{write:?}: the instance is not showing"));
                }
                return Ok(Some((at.to_vec(), *object, *trigger)));
            }
            Write::FireId { id, .. } => {
                if !self.live(at) {
                    return Err(format!("{write:?}: the instance is not showing"));
                }
                if self.made_at(at, *id).is_none() {
                    return Err(format!("{write:?}: {id} is not made here"));
                }
            }
            Write::Create { .. }
            | Write::MoveId { .. }
            | Write::SetId { .. }
            | Write::Drop { .. }
            | Write::Play { .. }
            | Write::PlayFollow { .. }
            | Write::Bind { .. }
            | Write::BindSource { .. }
            | Write::MotionInput { .. }
            | Write::MotionFire { .. }
            | Write::End { .. }
            | Write::Sleep { .. } => self.command(write)?,
        }
        Ok(None)
    }
}

fn upsert(held: &mut Vec<(ObjectId, StrId, Value)>, object: ObjectId, key: StrId, value: &Value) {
    match held.iter_mut().find(|(o, k, _)| *o == object && *k == key) {
        Some(found) => found.2 = value.clone(),
        None => held.push((object, key, value.clone())),
    }
}

impl Engine {
    /// An engine showing these instances, each with nothing written yet: a
    /// host holding a record made or loaded elsewhere.
    pub fn showing(instances: impl IntoIterator<Item = Instance>) -> Engine {
        Engine {
            instances: instances.into_iter().map(|i| (i, Scene::default())).collect(),
            left: Vec::new(),
            fired: Vec::new(),
            uses: Vec::new(),
        }
    }

    /// The same engine, told which regions of the plan are uses.
    pub fn with_uses(mut self, t: &Tables) -> Engine {
        self.uses = (0u32..)
            .zip(&t.regions)
            .filter(|(_, row)| row.kind == RegionKind::Use)
            .map(|(id, _)| RegionId::from_number(id))
            .collect();
        for (_, scene) in &mut self.instances {
            scene.uses.clone_from(&self.uses);
        }
        self
    }

    fn fresh_scene(&self) -> Scene {
        Scene {
            uses: self.uses.clone(),
            ..Scene::default()
        }
    }

    pub(crate) fn scene(&self, instance: Instance) -> Option<&Scene> {
        self.instances.iter().find(|(held, _)| *held == instance).map(|(_, scene)| scene)
    }

    /// Apply one step's effects in order, or say which write made no sense
    /// (the module note); the writes before it are applied.
    pub fn apply(&mut self, effects: &[Effect]) -> Result<(), String> {
        if effects.iter().any(|effect| matches!(effect, Effect::Present { .. } | Effect::Pop { .. } | Effect::Dismiss { .. })) {
            self.left.clear();
        }
        for effect in effects {
            match effect {
                Effect::Present { instance, .. } => {
                    if self.scene(*instance).is_some() {
                        return Err(format!("#{} is presented twice", instance.0));
                    }
                    let scene = self.fresh_scene();
                    self.instances.push((*instance, scene));
                }
                Effect::Pop { instance } => {
                    let (gone, kept): (Vec<(Instance, Scene)>, Vec<(Instance, Scene)>) =
                        core::mem::take(&mut self.instances).into_iter().partition(|(held, _)| held == instance);
                    self.instances = kept;
                    self.left.extend(gone);
                }
                Effect::Dismiss { .. } => self.left.append(&mut self.instances),
                Effect::Scene { instance, writes } => {
                    let Some((_, scene)) = self.instances.iter_mut().chain(self.left.iter_mut()).find(|(held, _)| held == instance) else {
                        return Err(format!("a scene for #{}, which is neither presented nor left", instance.0));
                    };
                    for write in writes {
                        if let Some((path, object, trigger)) = scene.apply(write)? {
                            self.fired.push((*instance, path, object, trigger));
                        }
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }

    /// Keep each instance's tree only while the view holds the instance
    /// (the module note).
    pub fn follow(&mut self, view: &View) {
        let fresh = self.fresh_scene();
        for (instance, scene) in &mut self.instances {
            let held = view.of(*instance).is_some_and(|held| held.state.is_some());
            if !held {
                scene.clone_from(&fresh);
            }
        }
    }

    /// One living instance carried from the use `from` names (a presented
    /// instance, or one that left, and the path to the use) to the one
    /// `into` names: the nodes at and under the one, and the objects made
    /// in them, move to the other, in place of what it held, and the use
    /// it came from holds nothing (the module note).
    pub fn carry(&mut self, into: (Instance, &[Step]), from: (Instance, &[Step])) -> Result<(), String> {
        let source = self
            .instances
            .iter_mut()
            .chain(self.left.iter_mut())
            .find(|(held, _)| *held == from.0)
            .map(|(_, scene)| scene)
            .ok_or_else(|| format!("a carry from #{}, which is not shown", from.0.0))?;
        let (moved, kept): (Vec<_>, Vec<_>) = core::mem::take(&mut source.nodes).into_iter().partition(|(at, _)| starts_with(at, from.1));
        source.nodes = kept;
        let (made, stayed): (Vec<_>, Vec<_>) = core::mem::take(&mut source.made).into_iter().partition(|made| starts_with(&made.at, from.1));
        source.made = stayed;
        let target = self
            .instances
            .iter_mut()
            .find(|(held, _)| *held == into.0)
            .map(|(_, scene)| scene)
            .ok_or_else(|| format!("a carry into #{}, which is not presented", into.0.0))?;
        target.remove_under(into.1);
        let moved_to = |at: &[Step]| {
            let mut path = into.1.to_vec();
            path.extend_from_slice(at.get(from.1.len()..).unwrap_or(&[]));
            path
        };
        for (at, node) in moved {
            target.nodes.push((moved_to(&at), node));
        }
        // What was made in the carried instance goes with it, and its ids
        // count as given in the instance it goes to.
        for one in made {
            target.given = target.given.max(one.id);
            target.made.push(Made { at: moved_to(&one.at), ..one });
        }
        Ok(())
    }

    /// Set the engine-held state of a live instance.
    pub fn set_held(&mut self, instance: Instance, path: &[Step], value: Value) -> Result<(), String> {
        let Some((_, scene)) = self.instances.iter_mut().find(|(held, _)| *held == instance) else {
            return Err(format!("#{} is not presented", instance.0));
        };
        if !scene.live(path) {
            return Err(format!("nothing is showing at {}", show_path(path)));
        }
        scene.node_mut(path).held = Some(value);
        Ok(())
    }

    /// The engine-held state of the instance at `path`.
    pub fn held(&self, instance: Instance, path: &[Step]) -> Option<&Value> {
        self.scene(instance)?.node(path)?.held.as_ref()
    }

    /// The rows mounted in `region` of the instance at `path`, in order.
    pub fn rows(&self, instance: Instance, path: &[Step], region: RegionId) -> Vec<Value> {
        self.scene(instance).map(|scene| scene.rows(path, region).to_vec()).unwrap_or_default()
    }

    /// The arm showing in `region` of the instance at `path`.
    pub fn arm_showing(&self, instance: Instance, path: &[Step], region: RegionId) -> Option<u32> {
        self.scene(instance)?.showing(path, region)
    }

    /// The ids of the objects made by command under the presented
    /// `instance` and still there, in the order made.
    pub fn made(&self, instance: Instance) -> Vec<u64> {
        self.scene(instance).map(|scene| scene.made.iter().map(|made| made.id).collect()).unwrap_or_default()
    }

    /// The objects made by command under the presented `instance` and
    /// still there, each with the path of the instance it was made in, in
    /// the order made.
    pub fn made_objects(&self, instance: Instance) -> &[Made] {
        self.scene(instance).map_or(&[], |scene| scene.made.as_slice())
    }

    /// Whether the object made by command with `id` is live in the instance
    /// at `(instance, path)`.
    pub fn has_made(&self, instance: Instance, path: &[Step], id: u64) -> bool {
        self.scene(instance).is_some_and(|scene| scene.made_at(path, id).is_some())
    }

    /// The last value written by `Write::SetId` to `property` of live made
    /// object `id` in the instance at `(instance, path)`.
    pub fn made_property(&self, instance: Instance, path: &[Step], id: u64, property: u16) -> Option<&CommandValue> {
        self.scene(instance)?
            .made_at(path, id)?
            .properties
            .iter()
            .find(|(key, _)| *key == property)
            .map(|(_, value)| value)
    }

    /// Whether the instance at `path` is live.
    pub fn live(&self, instance: Instance, path: &[Step]) -> bool {
        self.scene(instance).is_some_and(|scene| scene.live(path))
    }

    /// The last value written to `key` of `object` on the presented
    /// instance.
    pub fn property(&self, t: &Tables, instance: Instance, object: ObjectId, key: &str) -> Option<&Value> {
        self.property_at(t, instance, &[], object, key)
    }

    /// The last value written to `key` of `object` on the instance at
    /// `path`.
    pub fn property_at(&self, t: &Tables, instance: Instance, path: &[Step], object: ObjectId, key: &str) -> Option<&Value> {
        let node = self.scene(instance)?.node(path)?;
        node.properties
            .iter()
            .find(|(o, k, _)| *o == object && t.string(*k) == Some(key))
            .map(|(_, _, value)| value)
    }

    /// The last value written to `input` of `object` on the instance at
    /// `path`.
    pub fn input_at(&self, t: &Tables, instance: Instance, path: &[Step], object: ObjectId, input: &str) -> Option<&Value> {
        let node = self.scene(instance)?.node(path)?;
        node.inputs
            .iter()
            .find(|(o, k, _)| *o == object && t.string(*k) == Some(input))
            .map(|(_, _, value)| value)
    }

    /// How many times `trigger` of `object` on the instance at `path` fired.
    pub fn fired_count(&self, t: &Tables, instance: Instance, path: &[Step], object: ObjectId, trigger: &str) -> usize {
        self.fired
            .iter()
            .filter(|(i, at, o, k)| *i == instance && at.as_slice() == path && *o == object && t.string(*k) == Some(trigger))
            .count()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A use's instance, by its one step under the presented instance.
    fn use_at(region: u32) -> Vec<Step> {
        vec![Step { region: RegionId::from_number(region), key: Key::Arm(0) }]
    }

    /// Oracle: the module note. A carried instance takes what was made in
    /// it, so the instance it went into can set, make under and drop those
    /// objects, their ids count as given there, and the one it came from
    /// holds none of them.
    #[test]
    fn a_carried_use_takes_what_was_made_in_it() {
        let (from, into) = (use_at(4), use_at(7));
        let mut engine = Engine {
            uses: vec![RegionId::from_number(4), RegionId::from_number(7)],
            ..Engine::default()
        };
        let mut below = engine.fresh_scene();
        below.nodes.push((from.clone(), Node::default()));
        below.made = vec![
            Made { at: from.clone(), id: 1, parent: None, properties: Vec::new() },
            Made { at: from.clone(), id: 2, parent: Some(1), properties: Vec::new() },
        ];
        below.given = 2;
        let mut top = engine.fresh_scene();
        top.nodes.push((into.clone(), Node::default()));
        engine.instances = vec![(Instance(1), below), (Instance(2), top)];

        engine.carry((Instance(2), &into), (Instance(1), &from)).expect("the carry");

        let set = Write::SetId { at: into.clone(), id: 2, property: 7, value: CommandValue::Number(1.0) };
        let set_text = Write::SetId { at: into.clone(), id: 2, property: 9, value: CommandValue::Text("Ada".to_owned()) };
        let made_under = Write::Create { at: into.clone(), id: 3, kind: 1, parent: Some(ObjectRef::Id(1)), after: Some(ObjectRef::Id(2)) };
        engine
            .apply(&[Effect::Scene { instance: Instance(2), writes: vec![set, set_text, made_under] }])
            .expect("set and made under the carried objects");
        assert!(engine.has_made(Instance(2), &into, 1));
        assert!(engine.has_made(Instance(2), &into, 3));
        assert_eq!(engine.made_property(Instance(2), &into, 2, 7), Some(&CommandValue::Number(1.0)));
        assert_eq!(engine.made_property(Instance(2), &into, 2, 9), Some(&CommandValue::Text("Ada".to_owned())));
        let update_text = Write::SetId { at: into.clone(), id: 2, property: 9, value: CommandValue::Text("Grace".to_owned()) };
        engine
            .apply(&[Effect::Scene { instance: Instance(2), writes: vec![update_text] }])
            .expect("update property on live made object");
        assert_eq!(engine.made_property(Instance(2), &into, 2, 9), Some(&CommandValue::Text("Grace".to_owned())));
        let reused = Write::Create { at: into.clone(), id: 2, kind: 1, parent: Some(ObjectRef::Id(1)), after: None };
        assert!(engine.apply(&[Effect::Scene { instance: Instance(2), writes: vec![reused] }]).is_err(), "a carried id counts as given");
        engine
            .apply(&[Effect::Scene { instance: Instance(2), writes: vec![Write::Drop { at: into.clone(), id: 1, exit: None }] }])
            .expect("the drop");
        assert!(!engine.has_made(Instance(2), &into, 1));
        assert_eq!(engine.made_property(Instance(2), &into, 2, 9), None);
        let (_, top) = &engine.instances[1];
        assert!(top.made.is_empty(), "the drop took the carried objects and the one made under them: {:?}", top.made);
        let (_, below) = &engine.instances[0];
        assert!(below.made.is_empty(), "the use it came from holds nothing: {:?}", below.made);
    }
}
