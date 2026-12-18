#!/usr/bin/env node

const property = (key, kind, value) => ({ key, value: { kind, value } });
const dependency = (targetKey, reason) => ({ targetKey, reason });

const u = (key, value) => property(key, "uint", value);
const f = (key, value) => property(key, "double", value);
const s = (key, value) => property(key, "string", value);
const b = (key, value) => property(key, "bool", value);

const TYPE = {
  backboard: 23,
  keyedObject: 25,
  keyedProperty: 26,
  keyFrameDouble: 30,
  linearAnimation: 31,
  stateMachine: 53,
  numberInput: 56,
  layer: 57,
  triggerInput: 58,
  boolInput: 59,
  animationState: 61,
  anyState: 62,
  entryState: 63,
  exitState: 64,
  transition: 65,
  triggerCondition: 68,
  numberCondition: 70,
  boolCondition: 71,
  listener: 114,
  listenerTriggerChange: 115,
  listenerBoolChange: 117,
  listenerNumberChange: 118,
  fireEvent: 169,
};

const PROP = {
  name: 4,
  animationName: 55,
  keyedObjectId: 51,
  keyedPropertyKey: 53,
  fps: 56,
  duration: 57,
  speed: 58,
  loop: 59,
  workStart: 60,
  workEnd: 61,
  frame: 67,
  interpolation: 68,
  keyFrameDouble: 70,
  componentName: 138,
  numberValue: 140,
  boolValue: 141,
  animationStateAnimationId: 149,
  transitionToId: 151,
  transitionFlags: 152,
  transitionInputId: 155,
  transitionOp: 156,
  transitionValue: 157,
  transitionDuration: 158,
  transitionExitTime: 160,
  listenerTargetId: 224,
  listenerTypeValue: 225,
  listenerInputId: 227,
  listenerBoolValue: 228,
  listenerNumberValue: 229,
  listenerEventId: 399,
  fireEventId: 392,
  fireOccurs: 393,
  layerStateFlags: 536,
  randomWeight: 537,
};

const PROPERTY = {
  width: 7,
  height: 8,
  x: 11,
  y: 12,
};

const objects = [];
let animationIndex = 0;
let machineIndex = 0;

const pushObject = ({
  objectKey,
  stableSortKey,
  typeKey,
  properties = [],
  dependencies = [],
}) => {
  objects.push({
    objectKey,
    stableSortKey,
    typeKey,
    properties,
    dependencies,
  });
};

const addLinearAnimation = ({
  name,
  propertyKey = PROPERTY.x,
  frames,
  fps = 60,
  duration = 60,
  loopValue = 0,
}) => {
  const index = animationIndex++;
  const animationKey = `animation/${name}`;
  const sortPrefix = `2${String(index).padStart(3, "0")}`;

  pushObject({
    objectKey: animationKey,
    stableSortKey: `${sortPrefix}_animation_${name}`,
    typeKey: TYPE.linearAnimation,
    properties: [
      s(PROP.animationName, name),
      u(PROP.fps, fps),
      u(PROP.duration, duration),
      f(PROP.speed, 1),
      u(PROP.loop, loopValue),
      u(PROP.workStart, 0),
      u(PROP.workEnd, duration),
    ],
    dependencies: [dependency("artboard/main", "parent_child")],
  });

  const keyedObjectKey = `${animationKey}/object/artboard`;
  pushObject({
    objectKey: keyedObjectKey,
    stableSortKey: `${sortPrefix}_00_keyed_object_artboard`,
    typeKey: TYPE.keyedObject,
    properties: [u(PROP.keyedObjectId, 0)],
    dependencies: [dependency(animationKey, "import_context")],
  });

  const keyedPropertyKey = `${keyedObjectKey}/property/${propertyKey}`;
  pushObject({
    objectKey: keyedPropertyKey,
    stableSortKey: `${sortPrefix}_01_keyed_property_${propertyKey}`,
    typeKey: TYPE.keyedProperty,
    properties: [u(PROP.keyedPropertyKey, propertyKey)],
    dependencies: [dependency(keyedObjectKey, "import_context")],
  });

  frames.forEach((frame, frameIndex) => {
    pushObject({
      objectKey: `${keyedPropertyKey}/frame/${frame.frame}`,
      stableSortKey: `${sortPrefix}_02_${String(frameIndex).padStart(
        2,
        "0",
      )}_frame_${frame.frame}`,
      typeKey: TYPE.keyFrameDouble,
      properties: [
        u(PROP.frame, frame.frame),
        u(PROP.interpolation, 1),
        f(PROP.keyFrameDouble, frame.value),
      ],
      dependencies: [dependency(keyedPropertyKey, "import_context")],
    });
  });

  return index;
};

const constantAnimation = (name, value, propertyKey = PROPERTY.x) =>
  addLinearAnimation({
    name,
    propertyKey,
    frames: [
      { frame: 0, value },
      { frame: 60, value },
    ],
  });

const rampAnimation = ({
  name,
  from,
  to,
  propertyKey = PROPERTY.x,
  loopValue = 0,
}) =>
  addLinearAnimation({
    name,
    propertyKey,
    loopValue,
    frames: [
      { frame: 0, value: from },
      { frame: 60, value: to },
    ],
  });

const indexes = {
  idle: constantAnimation("idle_x_0", 0),
  anyWin: constantAnimation("priority_any_win_x_20", 20),
  currentWin: constantAnimation("priority_current_win_x_30", 30),
  randomA: constantAnimation("random_a_x_41", 41),
  randomB: constantAnimation("random_b_x_43", 43),
  mixA: constantAnimation("mix_a_x_0", 0),
  mixB: constantAnimation("mix_b_x_100", 100),
  mixC: constantAnimation("mix_c_x_200", 200),
  mixSourceRamp: rampAnimation({ name: "mix_source_ramp_x", from: 0, to: 100 }),
  exitRampOneShot: rampAnimation({ name: "exit_one_shot_ramp_x", from: 0, to: 100 }),
  exitRampLoop: rampAnimation({
    name: "exit_loop_ramp_x",
    from: 0,
    to: 100,
    loopValue: 1,
  }),
  exitRampPingPong: rampAnimation({
    name: "exit_ping_pong_ramp_x",
    from: 0,
    to: 100,
    loopValue: 2,
  }),
  exitTarget: constantAnimation("exit_target_x_300", 300),
  layerX: constantAnimation("trigger_layer_x_10", 10, PROPERTY.x),
  idleY: constantAnimation("idle_y_0", 0, PROPERTY.y),
  layerY: constantAnimation("trigger_layer_y_20", 20, PROPERTY.y),
};

pushObject({
  objectKey: "backboard",
  stableSortKey: "000_backboard",
  typeKey: TYPE.backboard,
});

pushObject({
  objectKey: "artboard/main",
  stableSortKey: "100_artboard_main",
  typeKey: 1,
  properties: [
    s(PROP.name, "State Machine Behavior Artboard"),
    f(PROPERTY.width, 100),
    f(PROPERTY.height, 100),
    f(PROPERTY.x, 0),
    f(PROPERTY.y, 0),
  ],
  dependencies: [dependency("backboard", "parent_child")],
});

pushObject({
  objectKey: "event/transition",
  stableSortKey: "110_event_transition",
  typeKey: 128,
  properties: [s(PROP.name, "transition-event")],
  dependencies: [dependency("artboard/main", "parent_child")],
});

const addMachine = ({ name, inputs = [], layers, listeners = [] }) => {
  const thisMachineIndex = machineIndex++;
  const machineKey = `machine/${name}`;
  const sortPrefix = `3${String(thisMachineIndex).padStart(3, "0")}`;

  pushObject({
    objectKey: machineKey,
    stableSortKey: `${sortPrefix}_machine_${name}`,
    typeKey: TYPE.stateMachine,
    properties: [s(PROP.animationName, name)],
    dependencies: [dependency("artboard/main", "parent_child")],
  });

  const inputIndexById = new Map();
  inputs.forEach((input, inputIndex) => {
    inputIndexById.set(input.id, inputIndex);
    const inputType =
      input.type === "trigger"
        ? TYPE.triggerInput
        : input.type === "boolean"
          ? TYPE.boolInput
          : TYPE.numberInput;
    const properties = [s(PROP.componentName, input.name)];
    if (input.type === "boolean") properties.push(b(PROP.boolValue, Boolean(input.defaultValue)));
    if (input.type === "number") properties.push(f(PROP.numberValue, input.defaultValue ?? 0));
    pushObject({
      objectKey: `${machineKey}/input/${input.id}`,
      stableSortKey: `${sortPrefix}_${String(inputIndex).padStart(2, "0")}_input_${input.id}`,
      typeKey: inputType,
      properties,
      dependencies: [dependency(machineKey, "import_context")],
    });
  });

  layers.forEach((layer, layerIndex) => {
    const layerKey = `${machineKey}/layer/${layer.id}`;
    pushObject({
      objectKey: layerKey,
      stableSortKey: `${sortPrefix}_${String(layerIndex).padStart(2, "0")}_layer_${layer.id}`,
      typeKey: TYPE.layer,
      properties: [s(PROP.componentName, layer.name ?? layer.id)],
      dependencies: [dependency(machineKey, "import_context")],
    });

    const stateIndexById = new Map();
    layer.states.forEach((state, stateIndex) => {
      stateIndexById.set(state.id, stateIndex);
      const stateKey = `${layerKey}/state/${state.id}`;
      const properties = [];
      if (state.type === "animation") {
        properties.push(u(PROP.animationStateAnimationId, state.animationIndex));
      }
      if (state.flags) {
        properties.push(u(PROP.layerStateFlags, state.flags));
      }
      pushObject({
        objectKey: stateKey,
        stableSortKey: `${sortPrefix}_${String(layerIndex).padStart(
          2,
          "0",
        )}_${String(stateIndex).padStart(2, "0")}_state_${state.id}`,
        typeKey:
          state.type === "entry"
            ? TYPE.entryState
            : state.type === "any"
              ? TYPE.anyState
              : state.type === "exit"
                ? TYPE.exitState
                : TYPE.animationState,
        properties,
        dependencies: [dependency(layerKey, "import_context")],
      });
      (state.fireEvents ?? []).forEach((fireEvent, fireIndex) => {
        pushObject({
          objectKey: `${stateKey}/fireEvent/${fireIndex}`,
          stableSortKey: `${sortPrefix}_${String(layerIndex).padStart(
            2,
          )}_${String(stateIndex).padStart(2, "0")}_state_${state.id}_fire_event_${fireIndex}`,
          typeKey: TYPE.fireEvent,
          properties: [
            u(PROP.fireEventId, 1),
            u(PROP.fireOccurs, fireEvent.occurs === "atEnd" ? 1 : 0),
          ],
          dependencies: [dependency(stateKey, "import_context")],
        });
      });
    });

    layer.transitions.forEach((transition, transitionIndex) => {
      const transitionKey = `${layerKey}/transition/${transition.id}`;
      const flags = transition.flags ?? 0;
      const fromStateIndex = stateIndexById.get(transition.from);
      const transitionSortPrefix = `${sortPrefix}_${String(layerIndex).padStart(
        2,
        "0",
      )}_${String(fromStateIndex).padStart(2, "0")}_state_${
        transition.from
      }_transition_${String(transitionIndex).padStart(2, "0")}`;
      pushObject({
        objectKey: transitionKey,
        stableSortKey: `${transitionSortPrefix}_${transition.id}`,
        typeKey: TYPE.transition,
        properties: [
          u(PROP.transitionToId, stateIndexById.get(transition.to)),
          u(PROP.transitionFlags, flags),
          u(PROP.transitionDuration, transition.duration ?? 0),
          u(PROP.transitionExitTime, transition.exitTime ?? 0),
          u(PROP.randomWeight, transition.randomWeight ?? 1),
        ],
        dependencies: [dependency(`${layerKey}/state/${transition.from}`, "import_context")],
      });

      (transition.conditions ?? []).forEach((condition, conditionIndex) => {
        const conditionType =
          condition.kind === "trigger"
            ? TYPE.triggerCondition
            : condition.kind === "number"
              ? TYPE.numberCondition
              : TYPE.boolCondition;
        const properties =
          condition.kind === "trigger"
            ? [u(PROP.transitionInputId, inputIndexById.get(condition.inputId))]
            : condition.kind === "number"
              ? [
                  u(PROP.transitionInputId, inputIndexById.get(condition.inputId)),
                  u(PROP.transitionOp, condition.op ?? 3),
                  f(PROP.transitionValue, condition.value),
                ]
              : [
                  u(PROP.transitionInputId, inputIndexById.get(condition.inputId)),
                  u(PROP.transitionOp, condition.value === false ? 1 : 0),
                ];
        pushObject({
          objectKey: `${transitionKey}/condition/${conditionIndex}`,
          stableSortKey: `${transitionSortPrefix}_condition_${conditionIndex}`,
          typeKey: conditionType,
          properties,
          dependencies: [
            dependency(transitionKey, "import_context"),
            dependency(`${machineKey}/input/${condition.inputId}`, "explicit_reference"),
          ],
        });
      });

      (transition.fireEvents ?? []).forEach((fireEvent, fireIndex) => {
        pushObject({
          objectKey: `${transitionKey}/fireEvent/${fireIndex}`,
          stableSortKey: `${transitionSortPrefix}_fire_event_${fireIndex}`,
          typeKey: TYPE.fireEvent,
          properties: [
            u(PROP.fireEventId, 1),
            u(PROP.fireOccurs, fireEvent.occurs === "atEnd" ? 1 : 0),
          ],
          dependencies: [dependency(transitionKey, "import_context")],
        });
      });
    });
  });

  listeners.forEach((listener, listenerIndex) => {
    const listenerKey = `${machineKey}/listener/${listener.id}`;
    const listenerSortPrefix = `${sortPrefix}_listener_${String(
      listenerIndex,
    ).padStart(2, "0")}`;
    pushObject({
      objectKey: listenerKey,
      stableSortKey: `${listenerSortPrefix}_${listener.id}`,
      typeKey: TYPE.listener,
      properties: [
        s(PROP.componentName, listener.name ?? listener.id),
        u(PROP.listenerTargetId, listener.targetId ?? 0),
        u(PROP.listenerTypeValue, listener.listenerTypeValue ?? 5),
        u(PROP.listenerEventId, listener.eventId ?? 1),
      ],
      dependencies: [dependency(machineKey, "import_context")],
    });

    (listener.actions ?? []).forEach((action, actionIndex) => {
      const actionKey = `${listenerKey}/action/${action.id}`;
      const commonProperties = [
        u(PROP.listenerInputId, inputIndexById.get(action.inputId)),
      ];
      if (action.type === "boolChange") {
        commonProperties.push(
          u(
            PROP.listenerBoolValue,
            action.value === "toggle" ? 2 : action.value ? 1 : 0,
          ),
        );
      }
      if (action.type === "numberChange") {
        commonProperties.push(f(PROP.listenerNumberValue, action.value));
      }
      pushObject({
        objectKey: actionKey,
        stableSortKey: `${listenerSortPrefix}_action_${String(actionIndex).padStart(2, "0")}_${action.id}`,
        typeKey:
          action.type === "triggerChange"
            ? TYPE.listenerTriggerChange
            : action.type === "boolChange"
              ? TYPE.listenerBoolChange
              : TYPE.listenerNumberChange,
        properties: commonProperties,
        dependencies: [
          dependency(listenerKey, "import_context"),
          dependency(`${machineKey}/input/${action.inputId}`, "explicit_reference"),
        ],
      });
    });
  });
};

const baseStates = (initialAnimationIndex) => [
  { id: "entry", type: "entry" },
  { id: "any", type: "any" },
  { id: "exit", type: "exit" },
  { id: "idle", type: "animation", animationIndex: initialAnimationIndex },
];

addMachine({
  name: "priority_any_before_current",
  inputs: [{ id: "go", name: "go", type: "trigger" }],
  layers: [
    {
      id: "base",
      states: [
        ...baseStates(indexes.idle),
        { id: "anyWin", type: "animation", animationIndex: indexes.anyWin },
        { id: "currentWin", type: "animation", animationIndex: indexes.currentWin },
      ],
      transitions: [
        { id: "entry_idle", from: "entry", to: "idle" },
        { id: "any_win", from: "any", to: "anyWin", conditions: [{ kind: "trigger", inputId: "go" }] },
        { id: "current_win", from: "idle", to: "currentWin", conditions: [{ kind: "trigger", inputId: "go" }] },
      ],
    },
  ],
});

addMachine({
  name: "priority_current_fallback",
  inputs: [{ id: "go", name: "go", type: "trigger" }],
  layers: [
    {
      id: "base",
      states: [
        ...baseStates(indexes.idle),
        { id: "currentWin", type: "animation", animationIndex: indexes.currentWin },
      ],
      transitions: [
        { id: "entry_idle", from: "entry", to: "idle" },
        { id: "current_win", from: "idle", to: "currentWin", conditions: [{ kind: "trigger", inputId: "go" }] },
      ],
    },
  ],
});

addMachine({
  name: "weighted_random_transition",
  layers: [
    {
      id: "base",
      states: [
        { id: "entry", type: "entry" },
        { id: "any", type: "any" },
        { id: "exit", type: "exit" },
        { id: "source", type: "animation", animationIndex: indexes.idle, flags: 1 },
        { id: "randomA", type: "animation", animationIndex: indexes.randomA },
        { id: "randomB", type: "animation", animationIndex: indexes.randomB },
      ],
      transitions: [
        { id: "entry_source", from: "entry", to: "source" },
        { id: "random_a", from: "source", to: "randomA", randomWeight: 0 },
        { id: "random_b", from: "source", to: "randomB", randomWeight: 3 },
      ],
    },
  ],
});

addMachine({
  name: "transition_mixing",
  inputs: [{ id: "go", name: "go", type: "trigger" }],
  layers: [
    {
      id: "base",
      states: [
        ...baseStates(indexes.mixA),
        { id: "b", type: "animation", animationIndex: indexes.mixB },
      ],
      transitions: [
        { id: "entry_idle", from: "entry", to: "idle" },
        { id: "idle_b", from: "idle", to: "b", duration: 1000, conditions: [{ kind: "trigger", inputId: "go" }] },
      ],
    },
  ],
});

addMachine({
  name: "transition_fixed_mix_from",
  inputs: [{ id: "go", name: "go", type: "trigger" }],
  layers: [
    {
      id: "base",
      states: [
        ...baseStates(indexes.mixSourceRamp),
        { id: "b", type: "animation", animationIndex: indexes.mixB },
      ],
      transitions: [
        { id: "entry_idle", from: "entry", to: "idle" },
        { id: "idle_b", from: "idle", to: "b", duration: 1000, conditions: [{ kind: "trigger", inputId: "go" }] },
      ],
    },
  ],
});

addMachine({
  name: "transition_retarget_early_exit",
  inputs: [
    { id: "go", name: "go", type: "trigger" },
    { id: "skip", name: "skip", type: "trigger" },
  ],
  layers: [
    {
      id: "base",
      states: [
        ...baseStates(indexes.mixA),
        { id: "b", type: "animation", animationIndex: indexes.mixB },
        { id: "c", type: "animation", animationIndex: indexes.mixC },
      ],
      transitions: [
        { id: "entry_idle", from: "entry", to: "idle" },
        { id: "idle_b", from: "idle", to: "b", duration: 1000, flags: 1 << 5, conditions: [{ kind: "trigger", inputId: "go" }] },
        { id: "b_c", from: "b", to: "c", duration: 500, conditions: [{ kind: "trigger", inputId: "skip" }] },
      ],
    },
  ],
});

addMachine({
  name: "exit_time_normalized_one_shot",
  layers: [
    {
      id: "base",
      states: [
        ...baseStates(indexes.exitRampOneShot),
        { id: "target", type: "animation", animationIndex: indexes.exitTarget },
      ],
      transitions: [
        { id: "entry_idle", from: "entry", to: "idle" },
        { id: "idle_target", from: "idle", to: "target", flags: (1 << 2) | (1 << 3), exitTime: 50 },
      ],
    },
  ],
});

addMachine({
  name: "exit_time_seconds_one_shot",
  layers: [
    {
      id: "base",
      states: [
        ...baseStates(indexes.exitRampOneShot),
        { id: "target", type: "animation", animationIndex: indexes.exitTarget },
      ],
      transitions: [
        { id: "entry_idle", from: "entry", to: "idle" },
        { id: "idle_target", from: "idle", to: "target", flags: 1 << 2, exitTime: 250 },
      ],
    },
  ],
});

addMachine({
  name: "exit_time_loop_rebase",
  inputs: [{ id: "allow", name: "allow", type: "boolean", defaultValue: false }],
  layers: [
    {
      id: "base",
      states: [
        ...baseStates(indexes.exitRampLoop),
        { id: "target", type: "animation", animationIndex: indexes.exitTarget },
      ],
      transitions: [
        { id: "entry_idle", from: "entry", to: "idle" },
        {
          id: "idle_target",
          from: "idle",
          to: "target",
          flags: (1 << 2) | (1 << 3),
          exitTime: 25,
          conditions: [{ kind: "bool", inputId: "allow", value: true }],
        },
      ],
    },
  ],
});

addMachine({
  name: "exit_time_ping_pong",
  layers: [
    {
      id: "base",
      states: [
        ...baseStates(indexes.exitRampPingPong),
        { id: "target", type: "animation", animationIndex: indexes.exitTarget },
      ],
      transitions: [
        { id: "entry_idle", from: "entry", to: "idle" },
        { id: "idle_target", from: "idle", to: "target", flags: (1 << 2) | (1 << 3), exitTime: 75 },
      ],
    },
  ],
});

addMachine({
  name: "exit_time_pause_on_exit",
  layers: [
    {
      id: "base",
      states: [
        ...baseStates(indexes.exitRampOneShot),
        { id: "target", type: "animation", animationIndex: indexes.exitTarget },
      ],
      transitions: [
        { id: "entry_idle", from: "entry", to: "idle" },
        {
          id: "idle_target",
          from: "idle",
          to: "target",
          flags: (1 << 2) | (1 << 3) | (1 << 4),
          exitTime: 50,
          duration: 1000,
        },
      ],
    },
  ],
});

addMachine({
  name: "trigger_lifecycle_layers",
  inputs: [{ id: "go", name: "go", type: "trigger" }],
  layers: [
    {
      id: "x",
      states: [
        ...baseStates(indexes.idle),
        { id: "target", type: "animation", animationIndex: indexes.layerX },
      ],
      transitions: [
        { id: "entry_idle", from: "entry", to: "idle" },
        { id: "idle_target", from: "idle", to: "target", conditions: [{ kind: "trigger", inputId: "go" }] },
        { id: "target_idle", from: "target", to: "idle", conditions: [{ kind: "trigger", inputId: "go" }] },
      ],
    },
    {
      id: "y",
      states: [
        ...baseStates(indexes.idleY),
        { id: "target", type: "animation", animationIndex: indexes.layerY },
      ],
      transitions: [
        { id: "entry_idle", from: "entry", to: "idle" },
        { id: "idle_target", from: "idle", to: "target", conditions: [{ kind: "trigger", inputId: "go" }] },
        { id: "target_idle", from: "target", to: "idle", conditions: [{ kind: "trigger", inputId: "go" }] },
      ],
    },
  ],
});

addMachine({
  name: "listener_write_state_fire_ordering",
  inputs: [
    { id: "next", name: "next", type: "trigger" },
    { id: "allow", name: "allow", type: "boolean", defaultValue: false },
    { id: "amount", name: "amount", type: "number", defaultValue: 0 },
  ],
  layers: [
    {
      id: "x",
      states: [
        { id: "entry", type: "entry" },
        { id: "any", type: "any" },
        { id: "exit", type: "exit" },
        {
          id: "waiting",
          type: "animation",
          animationIndex: indexes.idle,
          fireEvents: [{ occurs: "atStart" }],
        },
        { id: "target", type: "animation", animationIndex: indexes.layerX },
      ],
      transitions: [
        { id: "entry_waiting", from: "entry", to: "waiting" },
        {
          id: "waiting_target",
          from: "waiting",
          to: "target",
          conditions: [
            { kind: "trigger", inputId: "next" },
            { kind: "boolean", inputId: "allow", value: true },
            { kind: "number", inputId: "amount", op: 3, value: 42 },
          ],
        },
        {
          id: "target_waiting",
          from: "target",
          to: "waiting",
          conditions: [{ kind: "trigger", inputId: "next" }],
        },
      ],
    },
    {
      id: "y",
      states: [
        ...baseStates(indexes.idleY),
        { id: "target", type: "animation", animationIndex: indexes.layerY },
      ],
      transitions: [
        { id: "entry_idle", from: "entry", to: "idle" },
        {
          id: "idle_target",
          from: "idle",
          to: "target",
          conditions: [
            { kind: "trigger", inputId: "next" },
            { kind: "boolean", inputId: "allow", value: true },
            { kind: "number", inputId: "amount", op: 3, value: 42 },
          ],
        },
        {
          id: "target_idle",
          from: "target",
          to: "idle",
          conditions: [{ kind: "trigger", inputId: "next" }],
        },
      ],
    },
  ],
  listeners: [
    {
      id: "event_to_inputs",
      name: "event-to-inputs",
      listenerTypeValue: 5,
      eventId: 1,
      actions: [
        { id: "allow", type: "boolChange", inputId: "allow", value: true },
        { id: "amount", type: "numberChange", inputId: "amount", value: 42 },
        { id: "next", type: "triggerChange", inputId: "next" },
      ],
    },
  ],
});

addMachine({
  name: "transition_fire_events",
  inputs: [{ id: "go", name: "go", type: "trigger" }],
  layers: [
    {
      id: "base",
      states: [
        ...baseStates(indexes.mixA),
        { id: "b", type: "animation", animationIndex: indexes.mixB },
      ],
      transitions: [
        { id: "entry_idle", from: "entry", to: "idle" },
        {
          id: "idle_b",
          from: "idle",
          to: "b",
          duration: 500,
          conditions: [{ kind: "trigger", inputId: "go" }],
          fireEvents: [{ occurs: "atStart" }, { occurs: "atEnd" }],
        },
      ],
    },
  ],
});

console.log(
  JSON.stringify(
    {
      schemaVersion: "runtime-graph.v1",
      objects,
    },
    null,
    2,
  ),
);
