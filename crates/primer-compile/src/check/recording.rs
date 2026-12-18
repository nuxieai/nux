//! Recording components: any component whose view writes a `recording-device`.
//!
//! A recording never ships with the Experience:
//! - The root component, any route-presented component, or any non-recording
//!   component that writes a `nux/recording` tag is refused (`recording.ships`).
//! - Any use of a recording component in another component's view (or in a
//!   `preview`) is refused (`recording.used`).
//! - On a recording component itself, the checker enforces:
//!   1. Its root element has a written `width` and `height`, each a whole,
//!      even number of points (`recording.size`).
//!   2. Its root element plays one timed `keyframes` block from start to
//!      finish with no duration, delay, count other than once, direction,
//!      fill, or `animation-timeline=` (`recording.animation`).
//!   3. Library rules held on `nux/recording` tags: one camera (`camera.one`),
//!      one export (`export.one`), 3D camera settings requiring a `"3d"` device
//!      (`camera.needs_3d`), `target` with two or more devices requiring
//!      `target-device=` (`camera.target_device`), unused keys on `"flat"` or
//!      `"none"` devices (`device.key_unused`), and an explicit curve on
//!      non-final `time`/`current-time` keys (`recording.time_curve`).

use super::Checker;
use crate::checked::{self as out, Expr, ExprKind, RecordingInfo, Shown, ViewNode};
use crate::hashed::HashSet;
use crate::library;
use crate::refusals::{self as ids, Edit, Raised, Remedy, Seen, Written};
use crate::syntax::{self as syn, Span};
use crate::words;

/// Camera attributes that apply only when at least one device has `look="3d"`.
const CAMERA_3D_ATTRIBUTES: &[&str] = &["yaw", "pitch", "focal-length", "aperture", "focus"];

impl<'a> Checker<'a> {
    /// Checks every component that writes any `nux/recording` tag, once all
    /// views and routes have been checked.
    pub(super) fn check_recordings(&mut self) {
        let count = self.components.len();
        let is_recording: Vec<bool> = self
            .meter
            .each(0..count)
            .map(|c| {
                self.components.get(c).is_some_and(|info| {
                    info.host_tags.iter().any(|tag| tag.library == library::RECORDING && tag.tag.text == library::RECORDING_DEVICE)
                })
            })
            .collect();
        let any_recording_tag = self
            .meter
            .each(0..count)
            .any(|c| self.components.get(c).is_some_and(|info| info.host_tags.iter().any(|tag| tag.library == library::RECORDING)));
        if !any_recording_tag {
            return;
        }
        let presented: HashSet<usize> = self.presented(self.root).into_iter().collect();

        // 1. Refuse `nux/recording` tags in components that ship (root,
        //    route-presented components, or non-recording components).
        for component in self.meter.each(0..count) {
            let Some(info) = self.components.get(component) else { continue };
            let first_tag = info
                .host_tags
                .iter()
                .find(|tag| tag.library == library::RECORDING && tag.tag.text == library::RECORDING_DEVICE)
                .or_else(|| info.host_tags.iter().find(|tag| tag.library == library::RECORDING))
                .map(|tag| (tag.tag.span, tag.tag.text.clone()));
            let Some((tag_span, tag_name)) = first_tag else { continue };
            let file = info.file;
            let comp_name = info.syntax.name.text.clone();
            if component == self.root {
                let message = format!("`{comp_name}` is the root component of the Experience and writes `{tag_name}`; a recording never ships");
                self.refuse(file, tag_span, ids::RECORDING_SHIPS, message, ids::RECORDING_SHIPS.remedy());
                continue;
            }
            if presented.contains(&component) {
                let message = format!("`{comp_name}` is presented by a route of the Experience and writes `{tag_name}`; a recording never ships");
                let fix = Remedy::written(
                    Written::RecordingShipsRoute,
                    format!("Remove `{tag_name}` from `{comp_name}`, or move the recording into its own component that no route presents."),
                );
                self.refuse(file, tag_span, ids::RECORDING_SHIPS, message, fix);
                continue;
            }
            if !is_recording.get(component).copied().unwrap_or(false) {
                let message = format!("`{comp_name}` writes `{tag_name}` without a `{}`, so it would ship with the Experience", library::RECORDING_DEVICE);
                let fix = Remedy::written(
                    Written::RecordingShipsStray,
                    format!("Move `{tag_name}` into a recording component whose view writes a `{}`, or remove it.", library::RECORDING_DEVICE),
                );
                self.refuse(file, tag_span, ids::RECORDING_SHIPS, message, fix);
            }
        }

        // 2. Refuse any use of a recording component inside another component.
        let uses = self.uses.clone();
        for (holder, edge) in self.meter.each(uses) {
            if !is_recording.get(edge.to).copied().unwrap_or(false) {
                continue;
            }
            if edge.to == self.root || (holder == self.root && presented.contains(&edge.to)) {
                continue;
            }
            let (Some(holder_info), Some(used_info)) = (self.components.get(holder), self.components.get(edge.to)) else { continue };
            let holder_file = holder_info.file;
            let holder_name = holder_info.syntax.name.text.clone();
            let used_file = used_info.file;
            let used_name = used_info.syntax.name.text.clone();
            let device_span = used_info
                .host_tags
                .iter()
                .find(|tag| tag.library == library::RECORDING && tag.tag.text == library::RECORDING_DEVICE)
                .map(|tag| tag.tag.span);
            let message = format!("`{used_name}` is a recording component and cannot be used in `{holder_name}`'s view");
            let mut raised = Raised::new(holder_file, edge.at, ids::RECORDING_USED, message, ids::RECORDING_USED.remedy());
            if let Some(at) = device_span {
                raised.also.push(Seen {
                    file: used_file,
                    at,
                    note: format!("`{used_name}` is a recording because it writes `{}` here", library::RECORDING_DEVICE),
                });
            }
            self.raise(raised);
        }

        // 3. Enforce the two recording rules on every non-shipping recording component.
        for component in self.meter.each(0..count) {
            if !is_recording.get(component).copied().unwrap_or(false) || component == self.root || presented.contains(&component) {
                continue;
            }
            if self.incomplete_component(component) {
                continue;
            }
            self.check_recording_component(component);
        }
    }

    fn check_recording_component(&mut self, component: usize) {
        let Some(info) = self.components.get(component) else { return };
        let file = info.file;
        let comp_name = info.syntax.name.text.clone();
        let comp_span = info.syntax.name.span;
        let root_wrote_animation = info.view_syntax.is_some_and(|nodes| {
            nodes.iter().any(|node| match node {
                syn::Node::Element(el) => el.attributes.iter().any(|attr| attr.name.text == words::ANIMATION),
                _ => false,
            })
        });
        let root_syntax = match info.view_syntax {
            Some([syn::Node::Element(el)]) => Some(el.span),
            _ => None,
        };
        let root = match info.view.as_slice() {
            [ViewNode::Element(root)] => Some(root.clone()),
            _ => None,
        };
        let Some(root) = root else {
            // One root element written, which the checked view lacks: return
            // quietly only when a reader or checker refusal was already raised
            // inside it; a host-read tag or component use alone is not a plain
            // root element and must still be refused `recording.size`.
            if root_syntax.is_some_and(|span| self.root_refused(file, span)) {
                return;
            }
            let message = format!("recording `{comp_name}` must have one root element with a written `width` and `height` in whole, even points");
            self.refuse(file, comp_span, ids::RECORDING_SIZE, message, ids::RECORDING_SIZE.remedy());
            return;
        };
        let tag = root.tag.text.as_str();
        let has_width = root.attributes.iter().any(|attr| attr.name.text == "width");
        let has_height = root.attributes.iter().any(|attr| attr.name.text == "height");
        let (width, height, size_ok) = if !has_width && !has_height {
            let message = format!(
                "recording `{comp_name}`'s root `{tag}` has no written `width` and `height`: a recording's `width` and `height` must each be a whole, even number of points"
            );
            self.refuse(file, root.tag.span, ids::RECORDING_SIZE, message, ids::RECORDING_SIZE.remedy());
            (Err(()), Err(()), false)
        } else {
            let width = even_points(&root, "width", &comp_name);
            let height = even_points(&root, "height", &comp_name);
            let mut ok = true;
            let width = match width {
                Ok(v) => Ok(v),
                Err((at, message)) => {
                    self.refuse(file, at, ids::RECORDING_SIZE, message, ids::RECORDING_SIZE.remedy());
                    ok = false;
                    Err(())
                }
            };
            let height = match height {
                Ok(v) => Ok(v),
                Err((at, message)) => {
                    self.refuse(file, at, ids::RECORDING_SIZE, message, ids::RECORDING_SIZE.remedy());
                    ok = false;
                    Err(())
                }
            };
            (width, height, ok)
        };

        let keyframes = match &root.animation {
            None if root_wrote_animation => None,
            None => {
                let message = format!(
                    "recording `{comp_name}`'s root `{tag}` has no `{}=`: a recording plays one timed `{}` block from start to finish",
                    words::ANIMATION,
                    words::KEYFRAMES
                );
                self.refuse(file, root.tag.span, ids::RECORDING_ANIMATION, message, ids::RECORDING_ANIMATION.remedy());
                None
            }
            Some(anim) => {
                let block = self.keyframes.get(anim.keyframes).and_then(|k| k.checked.as_ref());
                let block_name = block.map_or("", |b| b.name.text.as_str()).to_string();
                let timed = block.is_some_and(|b| b.timed);
                let bad = if !timed {
                    Some(format!(
                        "recording `{comp_name}`'s root `{tag}` plays `{block_name}`, which is written in percents: a recording's `{}` block must be written in times (`0s`, `3s`)",
                        words::KEYFRAMES
                    ))
                } else if anim.stretched {
                    Some(format!(
                        "recording `{comp_name}`'s root `{tag}` writes a duration on `{}=`: write `{}=\"{block_name}\"` alone so the block plays from start to finish",
                        words::ANIMATION,
                        words::ANIMATION
                    ))
                } else if anim.delay_written {
                    Some(format!(
                        "recording `{comp_name}`'s root `{tag}` writes a delay on `{}=`: write `{}=\"{block_name}\"` alone so the block plays from start to finish",
                        words::ANIMATION,
                        words::ANIMATION
                    ))
                } else if anim.infinite {
                    Some(format!(
                        "recording `{comp_name}`'s root `{tag}` repeats `{}=` with `{}`: write `{}=\"{block_name}\"` alone so the block plays once from start to finish",
                        words::ANIMATION,
                        words::INFINITE,
                        words::ANIMATION
                    ))
                } else if anim.direction_written {
                    Some(format!(
                        "recording `{comp_name}`'s root `{tag}` writes a direction on `{}=`: write `{}=\"{block_name}\"` alone so the block plays from start to finish",
                        words::ANIMATION,
                        words::ANIMATION
                    ))
                } else if anim.fill_written {
                    Some(format!(
                        "recording `{comp_name}`'s root `{tag}` writes a fill on `{}=`: write `{}=\"{block_name}\"` alone so the block plays from start to finish",
                        words::ANIMATION,
                        words::ANIMATION
                    ))
                } else if anim.follow.is_some() {
                    Some(format!(
                        "recording `{comp_name}`'s root `{tag}` drives `{}=` with `{}=`: write `{}=\"{block_name}\"` alone so the block plays from start to finish",
                        words::ANIMATION,
                        words::ANIMATION_TIMELINE,
                        words::ANIMATION
                    ))
                } else {
                    None
                };
                if let Some(message) = bad {
                    self.refuse(file, anim.span, ids::RECORDING_ANIMATION, message, ids::RECORDING_ANIMATION.remedy());
                    None
                } else {
                    Some(anim.keyframes)
                }
            }
        };

        self.check_recording_tags(component);

        if size_ok
            && let (Ok(width), Ok(height), Some(keyframes)) = (width, height, keyframes)
            && let Some(info) = self.components.get_mut(component)
        {
            info.recording = Some(RecordingInfo { width, height, keyframes });
        }
    }

    /// Whether a reader or checker refusal was already raised within `span` of
    /// `file`.
    fn root_refused(&self, file: usize, span: Span) -> bool {
        self.incomplete(file, span)
            || self.meter.each(&self.refusals).any(|raised| raised.file == file && span.start <= raised.at.start && raised.at.end <= span.end)
    }

    /// Checks recording-only rules across the `nux/recording` tags and their
    /// keyed headings in `component`:
    /// - `camera.one`, `export.one`
    /// - `camera.needs_3d`, `camera.target_device`
    /// - `device.key_unused`
    /// - `recording.time_curve`
    fn check_recording_tags(&mut self, component: usize) {
        let Some(info) = self.components.get(component) else { return };
        let comp_file = info.file;
        let comp_name = info.syntax.name.text.clone();
        let recording_tags: Vec<out::HostTagDecl> = self
            .meter
            .each(&info.host_tags)
            .filter(|tag| tag.library == library::RECORDING)
            .cloned()
            .collect();

        let mut devices = Vec::new();
        let mut cameras = Vec::new();
        let mut exports = Vec::new();
        for (idx, tag) in self.meter.each(recording_tags.iter().enumerate()) {
            match tag.tag.text.as_str() {
                library::RECORDING_DEVICE => devices.push(idx),
                library::RECORDING_CAMERA => cameras.push(idx),
                library::RECORDING_EXPORT => exports.push(idx),
                _ => {}
            }
        }

        // 1. One camera per recording (`camera.one`).
        if let Some(first_cam) = cameras.first().and_then(|&idx| recording_tags.get(idx)) {
            let first_span = first_cam.tag.span;
            for &idx in self.meter.each(cameras.iter().skip(1)) {
                let Some(cam) = recording_tags.get(idx) else { continue };
                let message = format!("recording `{comp_name}` already has a `{}`: a recording has one camera", library::RECORDING_CAMERA);
                let mut raised = Raised::new(comp_file, cam.tag.span, ids::CAMERA_ONE, message, ids::CAMERA_ONE.remedy());
                raised.also.push(Seen {
                    file: comp_file,
                    at: first_span,
                    note: format!("the first `{}` is here", library::RECORDING_CAMERA),
                });
                self.raise(raised);
            }
        }

        // 2. One export per recording (`export.one`).
        if let Some(first_exp) = exports.first().and_then(|&idx| recording_tags.get(idx)) {
            let first_span = first_exp.tag.span;
            for &idx in self.meter.each(exports.iter().skip(1)) {
                let Some(exp) = recording_tags.get(idx) else { continue };
                let message = format!("recording `{comp_name}` already has a `{}`: a recording has one export", library::RECORDING_EXPORT);
                let mut raised = Raised::new(comp_file, exp.tag.span, ids::EXPORT_ONE, message, ids::EXPORT_ONE.remedy());
                raised.also.push(Seen {
                    file: comp_file,
                    at: first_span,
                    note: format!("the first `{}` is here", library::RECORDING_EXPORT),
                });
                self.raise(raised);
            }
        }

        let has_3d_device = self
            .meter
            .each(&devices)
            .any(|&idx| recording_tags.get(idx).is_some_and(|tag| device_look(tag) == "3d"));
        let device_count = devices.len();
        let first_device_id = self
            .meter
            .each(&devices)
            .find_map(|&idx| recording_tags.get(idx).and_then(|tag| tag.id.as_ref().map(|id| id.text.clone())));

        // 3. Camera rules on the recording's camera (`camera.needs_3d`, `camera.target_device`).
        if let Some(cam) = cameras.first().and_then(|&idx| recording_tags.get(idx)) {
            if !has_3d_device {
                for attr in self.meter.each(&cam.attributes) {
                    if !CAMERA_3D_ATTRIBUTES.contains(&attr.name.as_str()) {
                        continue;
                    }
                    let message = camera_3d_message(&attr.name, &comp_name);
                    let ways = ["give a device `look=\"3d\"`".to_string(), format!("remove `{}`", attr.name)];
                    let fix = Remedy::one_of(Written::CameraNeeds3dWritten, "", &ways, ".");
                    self.meter.charge(message.len());
                    self.refuse(comp_file, attr.span, ids::CAMERA_NEEDS_3D, message, fix);
                }
                for join in self.meter.each(&cam.joins) {
                    let block_file = self.keyframes.get(join.animation.keyframes).map_or(comp_file, |k| k.file);
                    let mut reported: Vec<&str> = Vec::new();
                    for frame in self.meter.each(&join.frames) {
                        for key in self.meter.each(&frame.keys) {
                            if !CAMERA_3D_ATTRIBUTES.contains(&key.attribute.as_str()) || reported.contains(&key.attribute.as_str()) {
                                continue;
                            }
                            reported.push(key.attribute.as_str());
                            let message = camera_3d_message(&key.attribute, &comp_name);
                            let ways = ["give a device `look=\"3d\"`".to_string(), format!("remove these `{}` keys", key.attribute)];
                            let fix = Remedy::one_of(Written::CameraNeeds3dKeyed, "", &ways, ".");
                            let cam_note = match &cam.id {
                                Some(id) => format!("`\"{}\"` is a `{}` here", id.text, library::RECORDING_CAMERA),
                                None => format!("`{}` is here", library::RECORDING_CAMERA),
                            };
                            self.meter.charge(message.len());
                            let mut raised = Raised::new(block_file, key.span, ids::CAMERA_NEEDS_3D, message, fix);
                            raised.also.push(Seen { file: comp_file, at: cam.tag.span, note: cam_note });
                            self.raise(raised);
                        }
                    }
                }
            }

            let has_target_device = self.meter.each(&cam.attributes).any(|attr| attr.name == library::RECORDING_TARGET_DEVICE);
            if device_count >= 2 && !has_target_device {
                let written_target = self.meter.each(&cam.attributes).find_map(|attr| {
                    if attr.name == "target"
                        && let out::HostTagValue::ElementId(Some(target_id)) = &attr.value
                    {
                        return Some((comp_file, attr.span, target_id.clone(), false));
                    }
                    None
                });
                let keyed_target = if written_target.is_none() {
                    let mut found = None;
                    'joins: for join in self.meter.each(&cam.joins) {
                        let block_file = self.keyframes.get(join.animation.keyframes).map_or(comp_file, |k| k.file);
                        for frame in self.meter.each(&join.frames) {
                            for key in self.meter.each(&frame.keys) {
                                if key.attribute == "target"
                                    && let out::HostTagValue::ElementId(Some(target_id)) = &key.value
                                {
                                    found = Some((block_file, key.span, target_id.clone(), true));
                                    break 'joins;
                                }
                            }
                        }
                    }
                    found
                } else {
                    None
                };
                if let Some((target_file, target_span, target_id, is_keyed)) = written_target.or(keyed_target) {
                    let devices_said = if device_count == 2 { "Two devices".to_string() } else { format!("{device_count} devices") };
                    let message = format!(
                        "{devices_said} in `{comp_name}` could show `{target_id}`, and `{}` has no `{}`",
                        library::RECORDING_CAMERA,
                        library::RECORDING_TARGET_DEVICE
                    );
                    let fix = match &first_device_id {
                        Some(dev_id) => Remedy::written(
                            Written::CameraTargetDeviceNamed,
                            format!("Add `{}=\"{dev_id}\"` on `{}` to say which device shows `{target_id}`.", library::RECORDING_TARGET_DEVICE, library::RECORDING_CAMERA),
                        ),
                        None => Remedy::written(
                            Written::CameraTargetDeviceUnnamed,
                            format!(
                                "Give the target `{}` an `id`, such as `id=\"phone\"`, and add `{}=\"phone\"` on `{}`.",
                                library::RECORDING_DEVICE,
                                library::RECORDING_TARGET_DEVICE,
                                library::RECORDING_CAMERA
                            ),
                        ),
                    };
                    self.meter.charge(message.len());
                    let mut raised = Raised::new(target_file, target_span, ids::CAMERA_TARGET_DEVICE, message, fix);
                    if is_keyed {
                        raised.also.push(Seen {
                            file: comp_file,
                            at: cam.tag.span,
                            note: format!("`{}` is here", library::RECORDING_CAMERA),
                        });
                    }
                    self.raise(raised);
                }
            }
        }

        // 4. Unused attributes and keys on `look="flat"` and `look="none"` devices (`device.key_unused`).
        for &dev_idx in self.meter.each(&devices) {
            let Some(dev) = recording_tags.get(dev_idx) else { continue };
            let look = device_look(dev);
            if look == "3d" {
                continue;
            }
            for attr in self.meter.each(&dev.attributes) {
                if !device_attr_unused(look, &attr.name) {
                    continue;
                }
                let message = device_unused_message(look, &attr.name);
                let ways = [format!("use `look=\"3d\"` on this `{}`", library::RECORDING_DEVICE), format!("remove `{}`", attr.name)];
                let fix = Remedy::one_of(Written::DeviceKeyUnusedWritten, "", &ways, ".");
                self.meter.charge(message.len());
                self.refuse(comp_file, attr.span, ids::DEVICE_KEY_UNUSED, message, fix);
            }
            for join in self.meter.each(&dev.joins) {
                let block_file = self.keyframes.get(join.animation.keyframes).map_or(comp_file, |k| k.file);
                let mut reported: Vec<&str> = Vec::new();
                for frame in self.meter.each(&join.frames) {
                    for key in self.meter.each(&frame.keys) {
                        if !device_attr_unused(look, &key.attribute) || reported.contains(&key.attribute.as_str()) {
                            continue;
                        }
                        reported.push(key.attribute.as_str());
                        let message = device_unused_message(look, &key.attribute);
                        let ways = [format!("use `look=\"3d\"` on this `{}`", library::RECORDING_DEVICE), format!("remove these `{}` keys", key.attribute)];
                        let fix = Remedy::one_of(Written::DeviceKeyUnusedKeyed, "", &ways, ".");
                        let dev_label = match &dev.id {
                            Some(id) => format!("`\"{}\"`", id.text),
                            None => format!("this `{}`", library::RECORDING_DEVICE),
                        };
                        self.meter.charge(message.len());
                        let mut raised = Raised::new(block_file, key.span, ids::DEVICE_KEY_UNUSED, message, fix);
                        raised.also.push(Seen {
                            file: comp_file,
                            at: dev.tag.span,
                            note: format!("{dev_label} has `look=\"{look}\"` here"),
                        });
                        self.raise(raised);
                    }
                }
            }
        }

        // 5. Explicit curve required on non-final `time` and `current-time` keys (`recording.time_curve`).
        for tag in self.meter.each(&recording_tags) {
            let Some((time_attr, what)) = (match tag.tag.text.as_str() {
                library::RECORDING_DEVICE => Some(("time", "take")),
                library::RECORDING_AUDIO => Some(("current-time", "audio")),
                _ => None,
            }) else {
                continue;
            };
            for join in self.meter.each(&tag.joins) {
                let last_time_frame = self
                    .meter
                    .each(join.frames.iter().enumerate())
                    .filter_map(|(idx, frame)| frame.keys.iter().any(|k| k.attribute == time_attr).then_some(idx)) // unmetered: keys of one frame
                    .last();
                let Some(last_idx) = last_time_frame else { continue };
                let Some((block_file, syntax, heading_span)) = self.keyframes.get(join.animation.keyframes).and_then(|info| {
                    let block = info.checked.as_ref()?;
                    let heading = block.headings.get(join.animation.heading?)?;
                    Some((info.file, info.syntax, heading.span))
                }) else {
                    continue;
                };
                let Some(written_heading) = self.meter.each(&syntax.headings).find(|h| h.span == heading_span) else { continue };
                for (idx, frame) in self.meter.each(join.frames.iter().enumerate()) {
                    if idx == last_idx || frame.curve.is_some() {
                        continue;
                    }
                    let Some(time_key) = frame.keys.iter().find(|k| k.attribute == time_attr) else { continue }; // unmetered: keys of one frame
                    let written_frame = self.meter.each(&written_heading.frames).find(|f| f.span == frame.span);
                    if written_frame.is_some_and(|f| f.attributes.iter().any(|a| a.name.text == words::TIMING_FUNCTION)) { // unmetered: attributes of one frame
                        continue;
                    }
                    let write = written_frame.and_then(|f| {
                        (f.span.start.line == f.span.end.line)
                            .then(|| f.attributes.last().map(|a| a.span.end))
                            .flatten()
                            .map(|end| Edit {
                                at: Span::new(end, end),
                                text: format!(" {}=\"linear\"", words::TIMING_FUNCTION),
                            })
                    });
                    let message = format!("`{time_attr}` is keyed with no curve, so it would ease and speed and slow the {what}");
                    self.raise(Raised {
                        write,
                        ..Raised::new(block_file, time_key.span, ids::RECORDING_TIME_CURVE, message, ids::RECORDING_TIME_CURVE.remedy())
                    });
                }
            }
        }
    }
}

fn device_look(tag: &out::HostTagDecl) -> &str {
    tag.attributes
        .iter() // unmetered: attributes of one device tag
        .find(|attr| attr.name == "look")
        .and_then(|attr| match &attr.value {
            out::HostTagValue::Choice(word) => Some(word.as_str()),
            _ => None,
        })
        .unwrap_or("3d")
}

fn device_attr_unused(look: &str, attr: &str) -> bool {
    match look {
        "flat" => matches!(attr, "rotate-x" | "rotate-y" | "translate-z"),
        "none" => matches!(attr, "rotate-x" | "rotate-y" | "rotate" | "translate-z"),
        _ => false,
    }
}

fn device_unused_message(look: &str, attr: &str) -> String {
    if look == "flat" {
        format!("a flat phone faces the camera, so `{attr}` does nothing on this `{}`", library::RECORDING_DEVICE)
    } else {
        format!(
            "a `{}` with `look=\"none\"` draws no phone, so `{attr}` does nothing (only `translate-x`, `translate-y`, `scale`, `opacity` and `time` apply)",
            library::RECORDING_DEVICE
        )
    }
}

fn camera_3d_message(attr: &str, comp_name: &str) -> String {
    match attr {
        "yaw" | "pitch" => format!("`{attr}` turns the camera around a 3D phone, and recording `{comp_name}` has no device with `look=\"3d\"`"),
        _ => format!("`{attr}` shapes a 3D camera lens, and recording `{comp_name}` has no device with `look=\"3d\"`"),
    }
}

/// Checks that `element` has a written `prop` (`width` or `height`) whose
/// value is a positive, whole, even number of points.
fn even_points(element: &out::ElementDecl, prop: &str, comp_name: &str) -> Result<u32, (Span, String)> {
    let tag = element.tag.text.as_str();
    let Some(attr) = element.attributes.iter().find(|attr| attr.name.text == prop) else {
        return Err((
            element.tag.span,
            format!("recording `{comp_name}`'s root `{tag}` has no written `{prop}`: a recording's `width` and `height` must each be a whole, even number of points"),
        ));
    };
    match &attr.value {
        Shown::Fixed(Expr { kind: ExprKind::Number(n), .. }) => {
            if n.is_finite() && *n >= 2.0 && *n <= f64::from(u32::MAX) && n.fract() == 0.0 {
                let whole = *n as u32;
                if whole % 2 == 0 {
                    return Ok(whole);
                }
            }
            Err((
                attr.span,
                format!("recording `{comp_name}`'s root `{tag}` has `{prop}={n}`, and a recording's `width` and `height` must each be a whole, even number of points"),
            ))
        }
        _ => Err((
            attr.span,
            format!("recording `{comp_name}`'s root `{tag}` must write `{prop}` as a whole, even number of points"),
        )),
    }
}
