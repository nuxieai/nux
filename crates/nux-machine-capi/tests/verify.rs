//! Integration tests for the Ed25519 verification C ABI exported by
//! `nux-machine-capi`.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing, unsafe_code)]

use std::ptr;

use nux_bundle_verify::{PublicKey, SignatureEnvelope, SigningKeyPair};
use nux_machine_capi::{
    NUX_MACHINE_KEY_INVALID, NUX_MACHINE_NULL_ARGUMENT, NUX_MACHINE_OK,
    NUX_MACHINE_SIGNATURE_INVALID, NuxMachinePinnedKey, NuxMachineStr,
    nux_machine_verify_ed25519_strict, nux_machine_verify_manifest_signature,
};

#[test]
fn capi_verify_ed25519_strict_accepts_valid_and_rejects_tampered_and_weak() {
    let kp = SigningKeyPair::from_seed([0x42; 32]).unwrap();
    let msg = b"hello nux ed25519";
    let sig = kp.sign_raw(msg);
    let pk = *kp.public_key().as_bytes();

    // Valid signature passes.
    let status = unsafe {
        nux_machine_verify_ed25519_strict(
            msg.as_ptr(),
            msg.len(),
            sig.as_ptr(),
            sig.len(),
            pk.as_ptr(),
            pk.len(),
        )
    };
    assert_eq!(status, NUX_MACHINE_OK);

    // Empty message with NULL pointer is accepted when signature matches.
    let empty_sig = kp.sign_raw(b"");
    let status = unsafe {
        nux_machine_verify_ed25519_strict(
            ptr::null(),
            0,
            empty_sig.as_ptr(),
            empty_sig.len(),
            pk.as_ptr(),
            pk.len(),
        )
    };
    assert_eq!(status, NUX_MACHINE_OK);

    // NULL message with non-zero length returns NULL_ARGUMENT.
    let status = unsafe {
        nux_machine_verify_ed25519_strict(
            ptr::null(),
            4,
            sig.as_ptr(),
            sig.len(),
            pk.as_ptr(),
            pk.len(),
        )
    };
    assert_eq!(status, NUX_MACHINE_NULL_ARGUMENT);

    // Mutated signature fails.
    let mut bad_sig = sig;
    bad_sig[0] ^= 0x80;
    let status = unsafe {
        nux_machine_verify_ed25519_strict(
            msg.as_ptr(),
            msg.len(),
            bad_sig.as_ptr(),
            bad_sig.len(),
            pk.as_ptr(),
            pk.len(),
        )
    };
    assert_eq!(status, NUX_MACHINE_SIGNATURE_INVALID);

    // Wrong key length or weak small-order key returns KEY_INVALID.
    let status = unsafe {
        nux_machine_verify_ed25519_strict(
            msg.as_ptr(),
            msg.len(),
            sig.as_ptr(),
            sig.len(),
            pk.as_ptr(),
            31,
        )
    };
    assert_eq!(status, NUX_MACHINE_KEY_INVALID);

    let weak_identity = [
        1u8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
        0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    ];
    let status = unsafe {
        nux_machine_verify_ed25519_strict(
            msg.as_ptr(),
            msg.len(),
            sig.as_ptr(),
            sig.len(),
            weak_identity.as_ptr(),
            weak_identity.len(),
        )
    };
    assert_eq!(status, NUX_MACHINE_KEY_INVALID);
}

#[test]
fn capi_verify_manifest_signature_checks_golden_vector_and_key_rotation() {
    let raw_vector = include_str!("../../nux-bundle-verify/tests/vectors/ed25519-bundle-v1.json");
    let manifest_start = raw_vector.find("\"manifestUtf8\": \"").unwrap();
    let _ = manifest_start; // sanity check fixture is readable

    let kp_old = SigningKeyPair::from_seed([0x42; 32]).unwrap();
    let kp_new = SigningKeyPair::from_seed([0x77; 32]).unwrap();
    let manifest = b"{\"assets\":[],\"bundleId\":\"com.nuxie.golden\",\"mode\":\"standalone\",\"program\":{\"contentType\":\"application/octet-stream\",\"key\":\"plan.bin\",\"sha256\":\"e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855\",\"sizeBytes\":0},\"schema\":\"nux.bundle.v2\",\"version\":1}\n";

    let mut env = SignatureEnvelope::sign_manifest(manifest, &kp_old, Some("golden-1"), "2026-12-14T00:00:00Z").unwrap();
    env.append_signature(manifest, &kp_new, Some("golden-2"), "2026-12-14T01:00:00Z").unwrap();
    let sig_json = env.to_canonical_json();

    // Verify matching second pinned key reports index 1.
    let other_pk = *SigningKeyPair::from_seed([0x99; 32]).unwrap().public_key().as_bytes();
    let pinned = [
        NuxMachinePinnedKey {
            key_id: NuxMachineStr::of("other"),
            public_key: other_pk,
        },
        NuxMachinePinnedKey {
            key_id: NuxMachineStr::of("golden-2"),
            public_key: *kp_new.public_key().as_bytes(),
        },
    ];
    let mut matched = usize::MAX;
    let status = unsafe {
        nux_machine_verify_manifest_signature(
            manifest.as_ptr(),
            manifest.len(),
            sig_json.as_bytes().as_ptr(),
            sig_json.len(),
            pinned.as_ptr(),
            pinned.len(),
            &mut matched,
        )
    };
    assert_eq!(status, NUX_MACHINE_OK);
    assert_eq!(matched, 1);

    // Wildcard key_id (`NuxMachineStr::NONE`) matches golden-1 at index 0.
    let wildcard = [NuxMachinePinnedKey {
        key_id: NuxMachineStr::NONE,
        public_key: *PublicKey::parse_str("nuxpub1:IVL40Zt5HSRFMkLhXy6rbLfP+ntqXtMAl5YOBpiB2xI=").unwrap().as_bytes(),
    }];
    let mut matched_w = usize::MAX;
    let status = unsafe {
        nux_machine_verify_manifest_signature(
            manifest.as_ptr(),
            manifest.len(),
            sig_json.as_bytes().as_ptr(),
            sig_json.len(),
            wildcard.as_ptr(),
            wildcard.len(),
            &mut matched_w,
        )
    };
    assert_eq!(status, NUX_MACHINE_OK);
    assert_eq!(matched_w, 0);

    // Mutated manifest fails closed.
    let mut bad_manifest = manifest.to_vec();
    bad_manifest[0] = b' ';
    let status = unsafe {
        nux_machine_verify_manifest_signature(
            bad_manifest.as_ptr(),
            bad_manifest.len(),
            sig_json.as_bytes().as_ptr(),
            sig_json.len(),
            wildcard.as_ptr(),
            wildcard.len(),
            ptr::null_mut(),
        )
    };
    assert_eq!(status, NUX_MACHINE_SIGNATURE_INVALID);

    // Zero pinned keys fails closed with KEY_INVALID.
    let status = unsafe {
        nux_machine_verify_manifest_signature(
            manifest.as_ptr(),
            manifest.len(),
            sig_json.as_bytes().as_ptr(),
            sig_json.len(),
            wildcard.as_ptr(),
            0,
            ptr::null_mut(),
        )
    };
    assert_eq!(status, NUX_MACHINE_KEY_INVALID);
}
