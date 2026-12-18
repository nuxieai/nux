#!/usr/bin/env node

const property = (key, kind, value) => ({ key, value: { kind, value } });
const dependency = (targetKey, reason) => ({ targetKey, reason });

const u = (key, value) => property(key, "uint", value);
const f = (key, value) => property(key, "double", value);
const s = (key, value) => property(key, "string", value);
const bytes = (key, value) => property(key, "bytes", value);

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
  animationState: 61,
  anyState: 62,
  entryState: 63,
  exitState: 64,
  transition: 65,
  triggerCondition: 68,
  blendStateDirect: 73,
  blendAnimation1D: 75,
  blendState1DInput: 76,
  blendAnimationDirect: 77,
  dataBindContext: 447,
  bindablePropertyNumber: 473,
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
  animationStateAnimationId: 149,
  transitionToId: 151,
  transitionFlags: 152,
  transitionInputId: 155,
  transitionDuration: 158,
  blendAnimationAnimationId: 165,
  blendAnimation1DValue: 166,
  blendState1DInputId: 167,
  blendAnimationDirectInputId: 168,
  blendAnimationDirectMixValue: 297,
  blendAnimationDirectBlendSource: 298,
  dataBindPropertyKey: 586,
  dataBindFlags: 587,
  dataBindContextSourcePathIds: 588,
  layerStateFlags: 536,
  bindablePropertyNumberValue: 636,
};

const PROPERTY = {
  width: 7,
  height: 8,
  x: 11,
  y: 12,
};

const BLEND_SOURCE = {
  input: 0,
  literal: 1,
  bindable: 2,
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

const rampAnimation = ({ name, from, to, propertyKey = PROPERTY.x }) =>
  addLinearAnimation({
    name,
    propertyKey,
    frames: [
      { frame: 0, value: from },
      { frame: 60, value: to },
    ],
  });

const indexes = {
  x0: constantAnimation("blend_x_0", 0),
  x100: constantAnimation("blend_x_100", 100),
  x200: constantAnimation("blend_x_200", 200),
  oneShotRamp: rampAnimation({ name: "blend_one_shot_ramp_x", from: 0, to: 100 }),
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
    s(PROP.name, "Blend State Behavior Artboard"),
    f(PROPERTY.width, 0),
    f(PROPERTY.height, 0),
    f(PROPERTY.x, 0),
    f(PROPERTY.y, 0),
  ],
  dependencies: [dependency("backboard", "parent_child")],
});

const addMachine = ({ name, inputs = [], layers }) => {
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
    pushObject({
      objectKey: `${machineKey}/input/${input.id}`,
      stableSortKey: `${sortPrefix}_${String(inputIndex).padStart(
        2,
        "0",
      )}_input_${input.id}`,
      typeKey: input.type === "trigger" ? TYPE.triggerInput : TYPE.numberInput,
      properties: [
        s(PROP.componentName, input.name),
        ...(input.type === "number" ? [f(PROP.numberValue, input.defaultValue ?? 0)] : []),
      ],
      dependencies: [dependency(machineKey, "import_context")],
    });
  });

  layers.forEach((layer, layerIndex) => {
    const layerKey = `${machineKey}/layer/${layer.id}`;
    pushObject({
      objectKey: layerKey,
      stableSortKey: `${sortPrefix}_${String(layerIndex).padStart(
        2,
        "0",
      )}_layer_${layer.id}`,
      typeKey: TYPE.layer,
      properties: [s(PROP.componentName, layer.name ?? layer.id)],
      dependencies: [dependency(machineKey, "import_context")],
    });

    const stateIndexById = new Map();
    layer.states.forEach((state, stateIndex) => {
      stateIndexById.set(state.id, stateIndex);
      const stateKey = `${layerKey}/state/${state.id}`;
      const properties = [];
      let typeKey = TYPE.animationState;
      if (state.type === "entry") typeKey = TYPE.entryState;
      if (state.type === "any") typeKey = TYPE.anyState;
      if (state.type === "exit") typeKey = TYPE.exitState;
      if (state.type === "blendDirect") typeKey = TYPE.blendStateDirect;
      if (state.type === "blend1D") {
        typeKey = TYPE.blendState1DInput;
        properties.push(u(PROP.blendState1DInputId, inputIndexById.get(state.inputId)));
      }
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
        typeKey,
        properties,
        dependencies: [dependency(layerKey, "import_context")],
      });

      (state.bindables ?? []).forEach((bindable, bindableIndex) => {
        const bindableKey = `${stateKey}/bindable/${bindable.id}`;
        pushObject({
          objectKey: bindableKey,
          stableSortKey: `${sortPrefix}_${String(layerIndex).padStart(
            2,
            "0",
          )}_${String(stateIndex).padStart(2, "0")}_state_${state.id}_bindable_${String(
            bindableIndex,
          ).padStart(2, "0")}`,
          typeKey: TYPE.bindablePropertyNumber,
          properties: [f(PROP.bindablePropertyNumberValue, bindable.value)],
          dependencies: [dependency(stateKey, "import_context")],
        });
        pushObject({
          objectKey: `${bindableKey}/dataBind`,
          stableSortKey: `${sortPrefix}_${String(layerIndex).padStart(
            2,
            "0",
          )}_${String(stateIndex).padStart(2, "0")}_state_${state.id}_bindable_${String(
            bindableIndex,
          ).padStart(2, "0")}_data_bind`,
          typeKey: TYPE.dataBindContext,
          properties: [
            u(PROP.dataBindPropertyKey, PROP.bindablePropertyNumberValue),
            u(PROP.dataBindFlags, 0),
            bytes(PROP.dataBindContextSourcePathIds, [0]),
          ],
          dependencies: [dependency(bindableKey, "data_bind_target")],
        });
      });

      (state.animations ?? []).forEach((animation, animationIndex) => {
        const blendAnimationKey = `${stateKey}/blendAnimation/${animation.id}`;
        if (state.type === "blend1D") {
          pushObject({
            objectKey: blendAnimationKey,
            stableSortKey: `${sortPrefix}_${String(layerIndex).padStart(
              2,
              "0",
            )}_${String(stateIndex).padStart(2, "0")}_state_${state.id}_blend_${String(
              animationIndex,
            ).padStart(2, "0")}`,
            typeKey: TYPE.blendAnimation1D,
            properties: [
              u(PROP.blendAnimationAnimationId, animation.animationIndex),
              f(PROP.blendAnimation1DValue, animation.value),
            ],
            dependencies: [dependency(stateKey, "import_context")],
          });
          return;
        }

        const properties = [
          u(PROP.blendAnimationAnimationId, animation.animationIndex),
          u(PROP.blendAnimationDirectBlendSource, animation.source),
        ];
        const dependencies = [dependency(stateKey, "import_context")];
        if (animation.source === BLEND_SOURCE.literal) {
          properties.push(f(PROP.blendAnimationDirectMixValue, animation.mix));
        } else if (animation.source === BLEND_SOURCE.input) {
          properties.push(
            u(PROP.blendAnimationDirectInputId, inputIndexById.get(animation.inputId)),
          );
          dependencies.push(
            dependency(`${machineKey}/input/${animation.inputId}`, "explicit_reference"),
          );
        } else if (animation.bindableId) {
          dependencies.push(
            dependency(`${stateKey}/bindable/${animation.bindableId}`, "explicit_reference"),
          );
          dependencies.push(
            dependency(
              `${stateKey}/bindable/${animation.bindableId}/dataBind`,
              "explicit_reference",
            ),
          );
        }

        pushObject({
          objectKey: blendAnimationKey,
          stableSortKey: `${sortPrefix}_${String(layerIndex).padStart(
            2,
            "0",
          )}_${String(stateIndex).padStart(2, "0")}_state_${state.id}_blend_${String(
            animationIndex,
          ).padStart(2, "0")}`,
          typeKey: TYPE.blendAnimationDirect,
          properties,
          dependencies,
        });
      });
    });

    layer.transitions.forEach((transition, transitionIndex) => {
      const transitionKey = `${layerKey}/transition/${transition.id}`;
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
          u(PROP.transitionFlags, transition.flags ?? 0),
          u(PROP.transitionDuration, transition.duration ?? 0),
        ],
        dependencies: [dependency(`${layerKey}/state/${transition.from}`, "import_context")],
      });

      (transition.conditions ?? []).forEach((condition, conditionIndex) => {
        pushObject({
          objectKey: `${transitionKey}/condition/${conditionIndex}`,
          stableSortKey: `${transitionSortPrefix}_condition_${conditionIndex}`,
          typeKey: TYPE.triggerCondition,
          properties: [u(PROP.transitionInputId, inputIndexById.get(condition.inputId))],
          dependencies: [
            dependency(transitionKey, "import_context"),
            dependency(`${machineKey}/input/${condition.inputId}`, "explicit_reference"),
          ],
        });
      });
    });
  });
};

const sentinelStates = [
  { id: "entry", type: "entry" },
  { id: "any", type: "any" },
  { id: "exit", type: "exit" },
];

const entryTransition = (to = "blend") => ({ id: `entry_${to}`, from: "entry", to });

addMachine({
  name: "blend_1d_active_pair",
  inputs: [{ id: "blend", name: "blend", type: "number", defaultValue: 0 }],
  layers: [
    {
      id: "base",
      states: [
        ...sentinelStates,
        {
          id: "blend",
          type: "blend1D",
          inputId: "blend",
          flags: 1 << 1,
          animations: [
            { id: "low", animationIndex: indexes.x0, value: 0 },
            { id: "mid", animationIndex: indexes.x100, value: 100 },
            { id: "high", animationIndex: indexes.x200, value: 200 },
          ],
        },
      ],
      transitions: [entryTransition()],
    },
  ],
});

[-25, 0, 50, 100, 125].forEach((mixValue) => {
  const label =
    mixValue < 0 ? "below" : mixValue > 100 ? "above" : String(mixValue);
  addMachine({
    name: `direct_clamp_literal_${label}`,
    layers: [
      {
        id: "base",
        states: [
          ...sentinelStates,
          {
            id: "blend",
            type: "blendDirect",
            animations: [
              {
                id: "literal",
                animationIndex: indexes.x100,
                source: BLEND_SOURCE.literal,
                mix: mixValue,
              },
            ],
          },
        ],
        transitions: [entryTransition()],
      },
    ],
  });
});

addMachine({
  name: "direct_clamp_input",
  inputs: [{ id: "amount", name: "amount", type: "number", defaultValue: 0 }],
  layers: [
    {
      id: "base",
      states: [
        ...sentinelStates,
        {
          id: "blend",
          type: "blendDirect",
          animations: [
            {
              id: "input",
              animationIndex: indexes.x100,
              source: BLEND_SOURCE.input,
              inputId: "amount",
            },
          ],
        },
      ],
      transitions: [entryTransition()],
    },
  ],
});

[-25, 0, 50, 100, 125].forEach((mixValue) => {
  const label =
    mixValue < 0 ? "below" : mixValue > 100 ? "above" : String(mixValue);
  addMachine({
    name: `direct_clamp_bindable_${label}`,
    layers: [
      {
        id: "base",
        states: [
          ...sentinelStates,
          {
            id: "blend",
            type: "blendDirect",
            bindables: [{ id: "mix", value: mixValue }],
            animations: [
              {
                id: "bindable",
                animationIndex: indexes.x100,
                source: BLEND_SOURCE.bindable,
                bindableId: "mix",
              },
            ],
          },
        ],
        transitions: [entryTransition()],
      },
    ],
  });
});

addMachine({
  name: "blend_state_mix_times_child_mix",
  inputs: [{ id: "go", name: "go", type: "trigger" }],
  layers: [
    {
      id: "base",
      states: [
        ...sentinelStates,
        { id: "idle", type: "animation", animationIndex: indexes.x0 },
        {
          id: "blend",
          type: "blendDirect",
          animations: [
            {
              id: "half",
              animationIndex: indexes.x100,
              source: BLEND_SOURCE.literal,
              mix: 50,
            },
          ],
        },
      ],
      transitions: [
        { id: "entry_idle", from: "entry", to: "idle" },
        {
          id: "idle_blend",
          from: "idle",
          to: "blend",
          duration: 1000,
          conditions: [{ inputId: "go" }],
        },
      ],
    },
  ],
});

addMachine({
  name: "blend_child_one_shot_stops",
  inputs: [{ id: "blend", name: "blend", type: "number", defaultValue: 100 }],
  layers: [
    {
      id: "base",
      states: [
        ...sentinelStates,
        {
          id: "blend",
          type: "blend1D",
          inputId: "blend",
          flags: 1 << 1,
          animations: [
            { id: "zero", animationIndex: indexes.x0, value: 0 },
            { id: "ramp", animationIndex: indexes.oneShotRamp, value: 100 },
          ],
        },
      ],
      transitions: [entryTransition()],
    },
  ],
});

addMachine({
  name: "transition_out_of_blend_source",
  inputs: [{ id: "go", name: "go", type: "trigger" }],
  layers: [
    {
      id: "base",
      states: [
        ...sentinelStates,
        {
          id: "blend",
          type: "blendDirect",
          animations: [
            {
              id: "half",
              animationIndex: indexes.x100,
              source: BLEND_SOURCE.literal,
              mix: 50,
            },
          ],
        },
        { id: "target", type: "animation", animationIndex: indexes.x200 },
      ],
      transitions: [
        { id: "entry_blend", from: "entry", to: "blend" },
        {
          id: "blend_target",
          from: "blend",
          to: "target",
          duration: 1000,
          conditions: [{ inputId: "go" }],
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
