#!/usr/bin/env node

const property = (key, kind, value) => ({ key, value: { kind, value } });
const dependency = (targetKey, reason) => ({ targetKey, reason });

const u = (key, value) => property(key, "uint", value);
const f = (key, value) => property(key, "double", value);
const s = (key, value) => property(key, "string", value);
const b = (key, value) => property(key, "bool", value);
const c = (key, value) => property(key, "color", value);

const objects = [];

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

const keyFrameConfig = {
  number: { typeKey: 30, propertyKey: 70, value: f },
  color: { typeKey: 37, propertyKey: 88, value: c },
  boolean: { typeKey: 84, propertyKey: 181, value: b },
  uint: { typeKey: 450, propertyKey: 631, value: u },
  id: { typeKey: 50, propertyKey: 122, value: u },
  string: { typeKey: 142, propertyKey: 280, value: s },
};

const addLinearAnimation = ({
  index,
  name,
  fps,
  duration,
  speed = 1,
  loopValue = 0,
  workStart = 0,
  workEnd = duration,
  enableWorkArea = false,
  quantize = false,
  keyedObjects,
}) => {
  const animationKey = `animation/${name}`;
  const sortPrefix = `2${String(index).padStart(2, "0")}`;

  pushObject({
    objectKey: animationKey,
    stableSortKey: `${sortPrefix}_animation_${name}`,
    typeKey: 31,
    properties: [
      s(55, name),
      u(56, fps),
      u(57, duration),
      f(58, speed),
      u(59, loopValue),
      u(60, workStart),
      u(61, workEnd),
      b(62, enableWorkArea),
      b(376, quantize),
    ],
    dependencies: [dependency("artboard/main", "parent_child")],
  });

  keyedObjects.forEach((keyedObject, keyedObjectIndex) => {
    const keyedObjectKey = `${animationKey}/object/${keyedObject.objectId}`;
    pushObject({
      objectKey: keyedObjectKey,
      stableSortKey: `${sortPrefix}_${String(keyedObjectIndex).padStart(
        2,
        "0",
      )}_keyed_object_${keyedObject.objectId}`,
      typeKey: 25,
      properties: [u(51, keyedObject.objectId)],
      dependencies: [dependency(animationKey, "import_context")],
    });

    keyedObject.properties.forEach((keyedProperty, propertyIndex) => {
      const propertyKey = `${keyedObjectKey}/property/${keyedProperty.name}`;
      pushObject({
        objectKey: propertyKey,
        stableSortKey: `${sortPrefix}_${String(keyedObjectIndex).padStart(
          2,
          "0",
        )}_${String(propertyIndex).padStart(2, "0")}_keyed_property_${
          keyedProperty.name
        }`,
        typeKey: 26,
        properties: [u(53, keyedProperty.propertyKey)],
        dependencies: [dependency(keyedObjectKey, "import_context")],
      });

      const frameConfig = keyFrameConfig[keyedProperty.valueType];
      keyedProperty.frames.forEach((frame, frameIndex) => {
        pushObject({
          objectKey: `${propertyKey}/frame/${frame.frame}`,
          stableSortKey: `${sortPrefix}_${String(keyedObjectIndex).padStart(
            2,
            "0",
          )}_${String(propertyIndex).padStart(2, "0")}_${String(
            frameIndex,
          ).padStart(2, "0")}_keyframe_${keyedProperty.name}`,
          typeKey: frameConfig.typeKey,
          properties: [
            u(67, frame.frame),
            u(68, frame.interpolationType ?? 1),
            frameConfig.value(frameConfig.propertyKey, frame.value),
          ],
          dependencies: [dependency(propertyKey, "import_context")],
        });
      });
    });
  });
};

pushObject({
  objectKey: "backboard",
  stableSortKey: "000_backboard",
  typeKey: 23,
});

pushObject({
  objectKey: "artboard/main",
  stableSortKey: "100_artboard_main",
  typeKey: 1,
  properties: [
    s(4, "Behavior Artboard"),
    f(7, 100),
    f(8, 100),
    f(11, 0),
    f(12, 0),
    b(196, false),
    u(236, 7),
    u(494, 1),
    u(583, 3),
  ],
  dependencies: [dependency("backboard", "parent_child")],
});

pushObject({
  objectKey: "layout/style",
  stableSortKey: "110_layout_style",
  typeKey: 420,
  properties: [
    s(4, "Force Full Mix Style"),
    u(5, 0),
    u(589, 2),
    u(590, 1),
    f(592, 0.25),
  ],
  dependencies: [dependency("artboard/main", "parent_child")],
});

pushObject({
  objectKey: "custom/color",
  stableSortKey: "120_custom_color",
  typeKey: 592,
  properties: [s(4, "Behavior Color"), u(5, 0), c(836, 0xff000000)],
  dependencies: [dependency("artboard/main", "parent_child")],
});

pushObject({
  objectKey: "layout/force-full-mix-target",
  stableSortKey: "130_layout_force_full_mix_target",
  typeKey: 409,
  properties: [
    s(4, "Force Full Mix Target"),
    u(5, 0),
    f(7, 100),
    f(8, 100),
    u(494, 1),
  ],
  dependencies: [dependency("artboard/main", "parent_child")],
});

[
  {
    name: "timing_one_shot_work_area",
    fps: 60,
    duration: 120,
    loopValue: 0,
    workStart: 30,
    workEnd: 90,
    enableWorkArea: true,
    frames: [
      { frame: 30, value: 30 },
      { frame: 90, value: 90 },
    ],
  },
  {
    name: "timing_loop_work_area",
    fps: 60,
    duration: 120,
    loopValue: 1,
    workStart: 30,
    workEnd: 90,
    enableWorkArea: true,
    frames: [
      { frame: 30, value: 30 },
      { frame: 90, value: 90 },
    ],
  },
  {
    name: "timing_ping_pong",
    fps: 60,
    duration: 60,
    loopValue: 2,
    frames: [
      { frame: 0, value: 0 },
      { frame: 60, value: 60 },
    ],
  },
  {
    name: "timing_negative_speed",
    fps: 60,
    duration: 60,
    speed: -1,
    loopValue: 0,
    frames: [
      { frame: 0, value: 0 },
      { frame: 60, value: 60 },
    ],
  },
  {
    name: "timing_quantize",
    fps: 10,
    duration: 10,
    loopValue: 0,
    quantize: true,
    frames: [
      { frame: 0, value: 0 },
      { frame: 10, value: 100 },
    ],
  },
].forEach((animation, index) => {
  addLinearAnimation({
    index,
    ...animation,
    keyedObjects: [
      {
        objectId: 0,
        properties: [
          {
            name: "originX",
            propertyKey: 11,
            valueType: "number",
            frames: animation.frames,
          },
        ],
      },
    ],
  });
});

addLinearAnimation({
  index: 5,
  name: "property_mixing_all_types",
  fps: 10,
  duration: 10,
  loopValue: 0,
  keyedObjects: [
    {
      objectId: 0,
      properties: [
        {
          name: "originX",
          propertyKey: 11,
          valueType: "number",
          frames: [
            { frame: 0, value: 0 },
            { frame: 10, value: 100 },
          ],
        },
        {
          name: "clip",
          propertyKey: 196,
          valueType: "boolean",
          frames: [
            { frame: 0, value: false },
            { frame: 10, value: true },
          ],
        },
        {
          name: "defaultStateMachineId",
          propertyKey: 236,
          valueType: "uint",
          frames: [
            { frame: 0, value: 7 },
            { frame: 10, value: 42 },
          ],
        },
        {
          name: "viewModelId",
          propertyKey: 583,
          valueType: "id",
          frames: [
            { frame: 0, value: 3 },
            { frame: 10, value: 9 },
          ],
        },
        {
          name: "name",
          propertyKey: 4,
          valueType: "string",
          frames: [
            { frame: 0, value: "Behavior Artboard" },
            { frame: 10, value: "Mixed Artboard" },
          ],
        },
      ],
    },
    {
      objectId: 2,
      properties: [
        {
          name: "customColor",
          propertyKey: 836,
          valueType: "color",
          frames: [
            { frame: 0, value: 0xff000000 },
            { frame: 10, value: 0xffffffff },
          ],
        },
      ],
    },
  ],
});

addLinearAnimation({
  index: 6,
  name: "force_full_mix_width",
  fps: 10,
  duration: 10,
  loopValue: 0,
  keyedObjects: [
    {
      objectId: 3,
      properties: [
        {
          name: "width",
          propertyKey: 7,
          valueType: "number",
          frames: [
            { frame: 0, value: 100 },
            { frame: 10, value: 300 },
          ],
        },
      ],
    },
  ],
});

process.stdout.write(
  `${JSON.stringify(
    {
      majorVersion: 7,
      minorVersion: 0,
      fileId: 1,
      objects,
    },
    null,
    2,
  )}\n`,
);
