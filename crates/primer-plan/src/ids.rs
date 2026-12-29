//! Typed row numbers, one per table, and a range of rows.
//!
//! Rows refer to each other by number. A number is only a number: whether it
//! names a row that exists is the loader's question, and the machine checks
//! again as it runs.

use core::marker::PhantomData;

/// A row number of one table.
pub trait RowId: Copy {
    fn from_number(number: u32) -> Self;
    fn number(self) -> u32;
    fn index(self) -> usize {
        // A u32 always fits a usize on the 32 and 64 bit targets we build.
        self.number() as usize
    }
}

macro_rules! row_id {
    ($($(#[$doc:meta])* $name:ident;)*) => {$(
        $(#[$doc])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub struct $name(pub u32);

        impl RowId for $name {
            fn from_number(number: u32) -> Self {
                Self(number)
            }
            fn number(self) -> u32 {
                self.0
            }
        }
    )*};
}

row_id! {
    /// A row of `types`.
    TypeId;
    /// A row of `fields`.
    FieldId;
    /// A row of `enum_values`.
    EnumValueId;
    /// A row of `variants`: one variant of a tagged enum.
    VariantId;
    /// A row of `variant_fields`: one payload field of a tagged enum variant.
    VariantFieldId;
    /// A row of `features`.
    FeatureId;
    /// A row of `slots`.
    SlotId;
    /// A row of `derives`.
    DeriveId;
    /// A row of `actions`.
    ActionId;
    /// A row of `writes`.
    WriteId;
    /// A row of `components`.
    ComponentId;
    /// A row of `props`: one prop of a component.
    PropId;
    /// A row of `component_slots`: one of a component's own slots.
    OwnSlotId;
    /// A row of `component_actions`: an action that writes only its
    /// component's own slots.
    ComponentActionId;
    /// A row of `bindings`: one property of one object worked out from a
    /// component's slots and props.
    BindingId;
    /// A row of `route_props`: what a route gives one prop of its component.
    RoutePropId;
    /// A row of `stack_routes`: one route of the router and the row of its
    /// stack that shows it.
    StackRouteId;
    /// A row of `path_params`: one parameter of a router's route.
    PathParamId;
    /// A row of `detents`: one height a sheet of the stack may rest at.
    DetentId;
    /// A row of `stack_props`: what a row of the stack gives one prop of its
    /// component.
    StackPropId;
    /// A row of `swipe_controls`: a control a swipe presses on a page of the
    /// stack.
    SwipeControlId;
    /// A row of `swipe_sides`: one side of a view `if` a swipe's control
    /// sits on.
    SwipeSideId;
    /// A row of `anchors`: one view element declaring `anchor="--name"`.
    AnchorId;
    /// A row of `overlays`: one anchored `overlay` element in a component's view.
    OverlayId;
    /// A row of `regions`: an `if`, its hidden form, a `match`, a `for` or a
    /// use in a component's view.
    RegionId;
    /// A row of `arms`: one branch of a region, or a `for`'s row template.
    ArmId;
    /// A row of `arm_props`: what an arm gives one prop of the component it
    /// instances.
    ArmPropId;
    /// A row of `elements`: one authored element of created content.
    ElementId;
    /// A row of `element_objects`: one engine object of an element.
    ElementObjectId;
    /// A row of `constants`: a property an element's object is made with.
    ConstantId;
    /// A row of `site_constants`: a constant property a placed use gives an
    /// object of one of the shown component's root elements.
    SiteConstantId;
    /// A row of `exit_animations`: a one-shot animation played when a made
    /// element is dropped.
    ExitAnimationId;
    /// A row of `exit_objects`: one engine object of an exit animation's
    /// definition.
    ExitObjectId;
    /// A row of `exit_constants`: a property an exit animation's object is
    /// made with.
    ExitConstantId;
    /// A row of `exit_targets`: one made object an exit animation keys.
    ExitTargetId;
    /// A row of `face_slots`: one face a running text style may switch to.
    FaceSlotId;
    /// A row of `follows`: one command-route follow motion owned by a component.
    FollowId;
    /// A row of `follow_parts`: one parentless engine object of a follow
    /// motion's definition.
    FollowPartId;
    /// A row of `follow_constants`: a constant property of a follow part.
    FollowConstantId;
    /// A row of `follow_targets`: one target slot of a follow motion's `PlayFollow`.
    FollowTargetId;
    /// A row of `motions`: one command-route time-based animation or animator owned by a component.
    MotionId;
    /// A row of `motion_parts`: one parentless engine object of a command-route motion's definition.
    MotionPartId;
    /// A row of `motion_constants`: a constant property of a command-route motion part.
    MotionConstantId;
    /// A row of `motion_targets`: one target slot of a command-route motion's `Play` / `Bind`.
    MotionTargetId;
    /// A row of `motion_inputs`: one component `InputRow` wired to a command-route animator's input part.
    MotionInputId;
    /// A row of `motion_triggers`: one component animator trigger wired to a command-route animator's trigger part.
    MotionTriggerId;
    /// A row of `handed`: one value an arm's action fill hands ahead.
    HandedId;
    /// A row of `inputs`: a value the machine hands an animator or a script.
    InputId;
    /// A row of `engine_events`: an engine event the plan asked to hear that
    /// is not a touch on a handled object.
    EngineEventId;
    /// A row of `event_arguments`: one argument an engine event hands what it
    /// does.
    EventArgumentId;
    /// An object of a component's part of the scene pool, by its number
    /// there. Opaque to the machine: the loader checks it only against the
    /// component's declared count, and the engine resolves it.
    ObjectId;
    /// A row of `routes`.
    RouteId;
    /// A row of `handlers`.
    HandlerId;
    /// A row of `arguments`: one argument a handler hands its action.
    ArgumentId;
    /// A row of `entries`.
    EntryId;
    /// A row of `entry_wait_reads`: one client read an entry waits for before starting.
    EntryWaitReadId;
    /// A row of `exits`.
    ExitId;
    /// A row of `externs`: a declaration of a send.
    ExternId;
    /// A row of `mutations`: a place an answer lands.
    MutationId;
    /// A row of `reads`: a value the root asks a source for.
    ReadId;
    /// A row of `refreshes`: one read a mutation asks again when its answer
    /// lands.
    RefreshId;
    /// A row of `prepared`: a read the server makes ahead of time.
    PreparedId;
    /// A row of `resources`: typed data coming in.
    ResourceId;
    /// A row of `facts`: a value the host works out and hands in.
    FactId;
    /// A row of `tasks`.
    TaskId;
    /// An entry of the string pool.
    StrId;
    /// An entry of the data pool (a constant).
    DataId;
}

/// A range of rows of one table: `len` rows from `start`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Rows<I> {
    pub start: u32,
    pub len: u32,
    marker: PhantomData<I>,
}

impl<I: RowId> Rows<I> {
    pub const fn new(start: u32, len: u32) -> Self {
        Self {
            start,
            len,
            marker: PhantomData,
        }
    }

    pub const fn empty() -> Self {
        Self::new(0, 0)
    }

    /// One past the last row, or `None` when that does not fit a `u32`.
    pub fn end(self) -> Option<u32> {
        self.start.checked_add(self.len)
    }

    /// Whether every row of the range is below `count`.
    pub fn within(self, count: usize) -> bool {
        self.end().is_some_and(|end| (end as usize) <= count)
    }

    /// The `i`th row of the range, if the range has one.
    pub fn nth(self, i: u32) -> Option<I> {
        if i < self.len {
            self.start.checked_add(i).map(I::from_number)
        } else {
            None
        }
    }

    /// The rows in order. A range whose end overflows yields the rows up to
    /// `u32::MAX`; the loader refuses such a range first.
    pub fn iter(self) -> impl Iterator<Item = I> {
        let end = self.start.saturating_add(self.len);
        (self.start..end).map(I::from_number)
    }
}
