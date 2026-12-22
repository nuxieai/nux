//! Static native capability manifest derived from compiled `tables.externs`.
//!
//! Native iOS and Android SDKs isolate sensitive OS frameworks (Photos,
//! Contacts, EventKit, CoreLocation, CoreBluetooth, HealthKit, FamilyControls,
//! Health Connect, etc.) behind optional artifacts. Computing required
//! capabilities purely from the externs a plan actually references ensures an
//! Experience never asks a host app for unused App Store / Play Store
//! entitlements or manifest permissions, without bumping the PRMP wire format.

use crate::{AnsweredBy, Place, Plan, Tables};

/// One native host capability referenced by an Experience's `nux/*` externs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum RequiredCapability {
    Notifications,
    Tracking,
    Camera,
    Microphone,
    Photos,
    PhotosAddOnly,
    Location,
    BackgroundLocation,
    Contacts,
    Calendar,
    Reminders,
    Bluetooth,
    Motion,
    LocalNetwork,
    SpeechRecognition,
    ScreenTime,
    ExactAlarm,
    BatteryOptimization,
    UsageAccess,
    Overlay,
    AppSettings,
    StorePurchase,
    StoreReview,
    StoreManageSubscriptions,
    StoreRedeemOfferCode,
    Health,
    AuthApple,
    AuthGoogle,
    AuthPasskey,
    AuthWeb,
    AuthBiometric,
    SystemShare,
    SystemPickMedia,
    SystemPickContact,
}

impl RequiredCapability {
    /// Stable dot-delimited identifier used in build manifests and SDK checks.
    pub const fn id(self) -> &'static str {
        match self {
            Self::Notifications => "nux/app.notifications",
            Self::Tracking => "nux/app.tracking",
            Self::Camera => "nux/app.camera",
            Self::Microphone => "nux/app.microphone",
            Self::Photos => "nux/app.photos",
            Self::PhotosAddOnly => "nux/app.photos_add_only",
            Self::Location => "nux/app.location",
            Self::BackgroundLocation => "nux/app.background_location",
            Self::Contacts => "nux/app.contacts",
            Self::Calendar => "nux/app.calendar",
            Self::Reminders => "nux/app.reminders",
            Self::Bluetooth => "nux/app.bluetooth",
            Self::Motion => "nux/app.motion",
            Self::LocalNetwork => "nux/app.local_network",
            Self::SpeechRecognition => "nux/app.speech_recognition",
            Self::ScreenTime => "nux/app.screen_time",
            Self::ExactAlarm => "nux/app.exact_alarm",
            Self::BatteryOptimization => "nux/app.battery_optimization",
            Self::UsageAccess => "nux/app.usage_access",
            Self::Overlay => "nux/app.overlay",
            Self::AppSettings => "nux/app.settings",
            Self::StorePurchase => "nux/store.purchase",
            Self::StoreReview => "nux/store.review",
            Self::StoreManageSubscriptions => "nux/store.manage_subscriptions",
            Self::StoreRedeemOfferCode => "nux/store.redeem_offer_code",
            Self::Health => "nux/health.health",
            Self::AuthApple => "nux/auth.apple",
            Self::AuthGoogle => "nux/auth.google",
            Self::AuthPasskey => "nux/auth.passkey",
            Self::AuthWeb => "nux/auth.web",
            Self::AuthBiometric => "nux/auth.biometric",
            Self::SystemShare => "nux/system.share",
            Self::SystemPickMedia => "nux/system.pick_media",
            Self::SystemPickContact => "nux/system.pick_contact",
        }
    }

    /// Maps a shipped `nux/*` extern `(library, name)` to the native capability
    /// it requires, if any.
    pub fn from_extern(library: &str, name: &str) -> Option<Self> {
        match (library, name) {
            ("nux/app", "notificationStatus" | "requestNotificationPermission") => {
                Some(Self::Notifications)
            }
            ("nux/app", "trackingStatus" | "requestTrackingPermission") => Some(Self::Tracking),
            ("nux/app", "cameraStatus" | "requestCameraPermission") => Some(Self::Camera),
            ("nux/app", "microphoneStatus" | "requestMicrophonePermission") => {
                Some(Self::Microphone)
            }
            ("nux/app", "photosStatus" | "requestPhotosPermission") => Some(Self::Photos),
            ("nux/app", "photosAddOnlyStatus" | "requestPhotosAddOnlyPermission") => {
                Some(Self::PhotosAddOnly)
            }
            ("nux/app", "locationStatus" | "requestLocationPermission") => Some(Self::Location),
            ("nux/app", "requestBackgroundLocationPermission") => Some(Self::BackgroundLocation),
            ("nux/app", "contactsStatus" | "requestContactsPermission") => Some(Self::Contacts),
            ("nux/app", "calendarStatus" | "requestCalendarPermission") => Some(Self::Calendar),
            ("nux/app", "remindersStatus" | "requestRemindersPermission") => Some(Self::Reminders),
            ("nux/app", "bluetoothStatus" | "requestBluetoothPermission") => Some(Self::Bluetooth),
            ("nux/app", "motionStatus" | "requestMotionPermission") => Some(Self::Motion),
            ("nux/app", "localNetworkStatus" | "requestLocalNetworkPermission") => {
                Some(Self::LocalNetwork)
            }
            ("nux/app", "speechRecognitionStatus" | "requestSpeechRecognitionPermission") => {
                Some(Self::SpeechRecognition)
            }
            ("nux/app", "screenTimeStatus" | "requestScreenTimePermission") => {
                Some(Self::ScreenTime)
            }
            ("nux/app", "exactAlarmStatus" | "requestExactAlarmPermission") => {
                Some(Self::ExactAlarm)
            }
            (
                "nux/app",
                "batteryOptimizationStatus" | "requestIgnoreBatteryOptimizations",
            ) => Some(Self::BatteryOptimization),
            ("nux/app", "usageAccessStatus" | "requestUsageAccessPermission") => {
                Some(Self::UsageAccess)
            }
            ("nux/app", "overlayStatus" | "requestOverlayPermission") => Some(Self::Overlay),
            ("nux/app", "openAppSettings") => Some(Self::AppSettings),
            ("nux/store", "product" | "purchase" | "restore") => Some(Self::StorePurchase),
            ("nux/store", "requestReview") => Some(Self::StoreReview),
            ("nux/store", "manageSubscriptions") => Some(Self::StoreManageSubscriptions),
            ("nux/store", "redeemOfferCode") => Some(Self::StoreRedeemOfferCode),
            ("nux/health", "healthAvailability" | "requestHealthAccess") => Some(Self::Health),
            ("nux/auth", "signInWithApple") => Some(Self::AuthApple),
            ("nux/auth", "signInWithGoogle") => Some(Self::AuthGoogle),
            ("nux/auth", "authenticatePasskey") => Some(Self::AuthPasskey),
            ("nux/auth", "authenticateWeb") => Some(Self::AuthWeb),
            ("nux/auth", "biometricCapability" | "authenticateBiometric") => {
                Some(Self::AuthBiometric)
            }
            ("nux/system", "share") => Some(Self::SystemShare),
            ("nux/system", "pickMedia") => Some(Self::SystemPickMedia),
            ("nux/system", "pickContact") => Some(Self::SystemPickContact),
            _ => None,
        }
    }
}

impl Tables {
    /// Deterministic, deduplicated, sorted list of native capabilities required
    /// by the `nux/*` externs referenced in this plan's tables.
    pub fn required_capabilities(&self) -> Vec<RequiredCapability> {
        let mut caps = Vec::new();
        for ext in &self.externs {
            if ext.place != Place::Client {
                continue;
            }
            let AnsweredBy::Library(lib_id) = ext.by else {
                continue;
            };
            let Some(lib) = self.string(lib_id) else {
                continue;
            };
            let Some(name) = self.string(ext.name) else {
                continue;
            };
            if let Some(cap) = RequiredCapability::from_extern(lib, name) {
                caps.push(cap);
            }
        }
        crate::compact_sort::sort_unstable(&mut caps);
        caps.dedup();
        caps
    }
    /// Deterministic, deduplicated, sorted string capability IDs required by
    /// `tables.externs`, combining built-in `nux/*` capabilities with any
    /// host-supplied `(library, extern_name) -> Option<&str>` capability
    /// metadata lookup.
    pub fn required_capability_ids<'a>(
        &self,
        extra: impl Fn(&str, &str) -> Option<&'a str>,
    ) -> Vec<String> {
        let mut ids: Vec<String> = Vec::new();
        for ext in &self.externs {
            if ext.place != Place::Client {
                continue;
            }
            let AnsweredBy::Library(lib_id) = ext.by else {
                continue;
            };
            let Some(lib) = self.string(lib_id) else {
                continue;
            };
            let Some(name) = self.string(ext.name) else {
                continue;
            };
            if let Some(cap) = RequiredCapability::from_extern(lib, name) {
                ids.push(cap.id().to_owned());
            }
            if let Some(custom) = extra(lib, name) {
                ids.push(custom.to_owned());
            }
        }
        crate::compact_sort::sort_unstable(&mut ids);
        ids.dedup();
        ids
    }
}

impl Plan {
    /// Deterministic, deduplicated, sorted list of native capabilities required
    /// by the `nux/*` externs referenced in this plan.
    pub fn required_capabilities(&self) -> Vec<RequiredCapability> {
        self.tables().required_capabilities()
    }

    /// Deterministic, deduplicated, sorted string capability IDs combining
    /// built-in `nux/*` capabilities with host-supplied extern metadata.
    pub fn required_capability_ids<'a>(
        &self,
        extra: impl Fn(&str, &str) -> Option<&'a str>,
    ) -> Vec<String> {
        self.tables().required_capability_ids(extra)
    }

    /// Sorted, deduplicated typed external-library host widget tags required by
    /// this plan (derived from `TYPE_HOST_MODULE` objects carrying
    /// `PROP_HOST_MODULE_KIND == HOST_MODULE_KIND_LIBRARY_WIDGET`).
    pub fn required_widgets(&self) -> Vec<String> {
        self.tables().required_widgets()
    }
}

impl Tables {
    /// Sorted, deduplicated typed external-library host widget tags instantiated
    /// in this plan's elements (`TYPE_HOST_MODULE` objects tagged with
    /// `PROP_HOST_MODULE_KIND == HOST_MODULE_KIND_LIBRARY_WIDGET`). Untyped
    /// trusted `[modules]` (`HOST_MODULE_KIND_CUSTOM`) are excluded.
    pub fn required_widgets(&self) -> Vec<String> {
        use std::collections::BTreeSet;
        use crate::EngineValue;
        use crate::property::app_keys;

        let mut tags: BTreeSet<String> = BTreeSet::new();
        for obj in &self.element_objects {
            if obj.kind != app_keys::TYPE_HOST_MODULE {
                continue;
            }
            let start = obj.constants.start as usize;
            let end = start.saturating_add(obj.constants.len as usize);
            let Some(consts) = self.constants.get(start..end) else {
                continue;
            };
            let is_library_widget = consts.iter().any(|c| {
                c.property == app_keys::PROP_HOST_MODULE_KIND
                    && c.value == EngineValue::Unsigned(app_keys::HOST_MODULE_KIND_LIBRARY_WIDGET)
            });
            if !is_library_widget {
                continue;
            }
            for c in consts {
                if c.property == app_keys::PROP_HOST_MODULE_TAG
                    && let EngineValue::Text(s_id) = c.value
                    && let Some(tag) = self.string(s_id)
                    && !tag.is_empty()
                {
                    tags.insert(tag.to_owned());
                }
            }
        }
        tags.into_iter().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Builder, Provides};

    #[test]
    fn required_widgets_extracts_sorted_deduplicated_library_widget_tags_only() -> Result<(), crate::LoadError> {
        use crate::property::app_keys;
        use crate::{ElementAt, EngineValue, MadeObject, Seat};

        let mut b = Builder::new("sample", "widgets", 1);
        let comp = b.component("App");
        let root_obj = b.object(comp, "root");
        let s_grid = b.string("ui-data-grid");
        let s_chart = b.string("ui-chart");
        let s_canvas = b.string("nuxie-canvas");
        let c_grid = [
            (app_keys::PROP_HOST_MODULE_TAG, EngineValue::Text(s_grid)),
            (app_keys::PROP_HOST_MODULE_KIND, EngineValue::Unsigned(app_keys::HOST_MODULE_KIND_LIBRARY_WIDGET)),
        ];
        let c_chart = [
            (app_keys::PROP_HOST_MODULE_TAG, EngineValue::Text(s_chart)),
            (app_keys::PROP_HOST_MODULE_KIND, EngineValue::Unsigned(app_keys::HOST_MODULE_KIND_LIBRARY_WIDGET)),
        ];
        let c_custom = [
            (app_keys::PROP_HOST_MODULE_TAG, EngineValue::Text(s_canvas)),
            (app_keys::PROP_HOST_MODULE_KIND, EngineValue::Unsigned(app_keys::HOST_MODULE_KIND_CUSTOM)),
        ];
        b.element(
            comp,
            ElementAt::Instance {
                holder: root_obj,
                seat: Seat { after: None, order: 0 },
            },
            &[
                MadeObject { kind: 409, parent: None, constants: &[], object: None },
                MadeObject { kind: app_keys::TYPE_HOST_MODULE, parent: Some(0), constants: &c_grid, object: None },
                MadeObject { kind: app_keys::TYPE_HOST_MODULE, parent: Some(0), constants: &c_chart, object: None },
                MadeObject { kind: app_keys::TYPE_HOST_MODULE, parent: Some(0), constants: &c_grid, object: None },
                MadeObject { kind: app_keys::TYPE_HOST_MODULE, parent: Some(0), constants: &c_custom, object: None },
            ],
        );

        let plan = Plan::load(b.finish(), &Provides::nothing())?;
        assert_eq!(plan.required_widgets(), vec!["ui-chart", "ui-data-grid"]);
        Ok(())
    }

    #[test]
    fn required_capabilities_excludes_server_externs() -> Result<(), crate::LoadError> {
        let mut server_b = Builder::new("sample", "sample", 1);
        let flag = server_b.boolean();
        let ty = server_b.shape(&[("can_prompt", flag)]);
        let ext = server_b.declare_source("cameraStatus", &[], Place::Server, ty);
        server_b.answered_by_library(ext, "nux/app");
        server_b.read("camera", ext, 0, |_| {});
        let server_plan = Plan::load(
            server_b.finish(),
            &Provides::nothing().performing([("cameraStatus", Place::Server)]),
        )?;
        assert!(server_plan.required_capabilities().is_empty());

        let mut client_b = Builder::new("sample", "sample", 1);
        let flag = client_b.boolean();
        let ty = client_b.shape(&[("can_prompt", flag)]);
        let ext = client_b.declare_source("cameraStatus", &[], Place::Client, ty);
        client_b.answered_by_library(ext, "nux/app");
        client_b.read("camera", ext, 0, |_| {});
        let client_plan = Plan::load(
            client_b.finish(),
            &Provides::nothing().performing([("cameraStatus", Place::Client)]),
        )?;
        assert_eq!(client_plan.required_capabilities(), vec![RequiredCapability::Camera]);
        Ok(())
    }
}
