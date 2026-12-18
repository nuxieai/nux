#!/usr/bin/env node

const property = (key, kind, value) => ({ key, value: { kind, value } });
const dependency = (targetKey, reason) => ({ targetKey, reason });

const u = (key, value) => property(key, "uint", value);
const f = (key, value) => property(key, "double", value);
const s = (key, value) => property(key, "string", value);
const bytes = (key, value) => property(key, "bytes", value);

const TYPE = {
  backboard: 23,
  artboard: 1,
  viewModelPropertyNumber: 431,
  viewModel: 435,
  viewModelInstance: 437,
  viewModelInstanceNumber: 442,
  dataBindContext: 447,
};

const PROP = {
  name: 4,
  width: 7,
  height: 8,
  artboardViewModelId: 583,
  viewModelId: 566,
  viewModelName: 557,
  viewModelPropertyId: 875,
  viewModelInstancePropertyId: 554,
  viewModelInstanceNumberValue: 575,
  dataBindPropertyKey: 586,
  dataBindFlags: 587,
  dataBindContextSourcePathIds: 588,
};

const DATA_BIND_FLAGS = {
  toSource: 1 << 0,
  twoWay: 1 << 1,
  once: 1 << 2,
  sourceToTargetRunsFirst: 1 << 3,
};

const scenarios = [
  { id: "toTarget", flags: 0 },
  { id: "toSource", flags: DATA_BIND_FLAGS.toSource },
  { id: "twoWayTargetFirst", flags: DATA_BIND_FLAGS.twoWay },
  {
    id: "twoWaySourceFirst",
    flags: DATA_BIND_FLAGS.twoWay | DATA_BIND_FLAGS.sourceToTargetRunsFirst,
  },
  { id: "onceToTarget", flags: DATA_BIND_FLAGS.once },
  { id: "liveToTarget", flags: 0 },
];

const objects = [
  {
    objectKey: "backboard",
    stableSortKey: "000_backboard",
    typeKey: TYPE.backboard,
    properties: [],
    dependencies: [],
  },
  {
    objectKey: "view_model/root",
    stableSortKey: "100_view_model_root",
    typeKey: TYPE.viewModel,
    properties: [s(PROP.viewModelName, "DataBind Behavior Root")],
    dependencies: [],
  },
];

scenarios.forEach((scenario, index) => {
  objects.push({
    objectKey: `view_model/property/${scenario.id}`,
    stableSortKey: `110_property_${String(index).padStart(2, "0")}_${scenario.id}`,
    typeKey: TYPE.viewModelPropertyNumber,
    properties: [
      s(PROP.viewModelName, scenario.id),
      u(PROP.viewModelPropertyId, index),
    ],
    dependencies: [dependency("view_model/root", "parent_child")],
  });
});

objects.push({
  objectKey: "view_model/instance/default",
  stableSortKey: "120_view_model_instance_default",
  typeKey: TYPE.viewModelInstance,
  properties: [s(PROP.name, "default"), u(PROP.viewModelId, 0)],
  dependencies: [dependency("view_model/root", "parent_child")],
});

scenarios.forEach((scenario, index) => {
  objects.push({
    objectKey: `view_model/instance/default/value/${scenario.id}`,
    stableSortKey: `130_value_${String(index).padStart(2, "0")}_${scenario.id}`,
    typeKey: TYPE.viewModelInstanceNumber,
    properties: [
      u(PROP.viewModelInstancePropertyId, index),
      f(PROP.viewModelInstanceNumberValue, 12.5),
    ],
    dependencies: [dependency("view_model/instance/default", "parent_child")],
  });
});

scenarios.forEach((scenario, index) => {
  const artboardKey = `artboard/${scenario.id}`;
  objects.push({
    objectKey: artboardKey,
    stableSortKey: `200_artboard_${String(index).padStart(2, "0")}_${scenario.id}`,
    typeKey: TYPE.artboard,
    properties: [
      s(PROP.name, scenario.id),
      f(PROP.width, 100),
      f(PROP.height, 100),
      u(PROP.artboardViewModelId, 0),
    ],
    dependencies: [dependency("backboard", "parent_child")],
  });
  objects.push({
    objectKey: `${artboardKey}/dataBind/width`,
    stableSortKey: `200_artboard_${String(index).padStart(2, "0")}_${scenario.id}_databind`,
    typeKey: TYPE.dataBindContext,
    properties: [
      u(PROP.dataBindPropertyKey, PROP.width),
      u(PROP.dataBindFlags, scenario.flags),
      bytes(PROP.dataBindContextSourcePathIds, [0, index]),
    ],
    dependencies: [dependency(artboardKey, "data_bind_target")],
  });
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
