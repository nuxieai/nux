//! This dedicated test binary isolates the process-global script VM seed.
#![cfg(feature = "luau-host")]

use nuxie_scripting::luau::{Function, Table};
use nuxie_scripting::vm::{ScriptVm, default_random_seed, set_default_random_seed};

#[test]
fn deterministic_seed_repeats_and_selects_the_safe_vm_sequence() {
    struct Restore(Option<i32>);
    impl Drop for Restore {
        fn drop(&mut self) {
            set_default_random_seed(self.0);
        }
    }
    let _restore = Restore(default_random_seed());
    fn sequence(seed: Option<i32>) -> [f64; 8] {
        set_default_random_seed(seed);
        let vm = ScriptVm::new();
        vm.install_rive_globals().unwrap();
        let math: Table = vm.lua().globals().get("math").unwrap();
        let random: Function = math.get("random").unwrap();
        std::array::from_fn(|_| random.call::<f64>(()).unwrap())
    }
    let first = sequence(Some(1));
    assert_eq!(first, sequence(Some(1)));
    let second = sequence(Some(42));
    assert_ne!(first, second);
    assert_eq!(second, sequence(Some(42)));
    // Negative signed seeds are accepted by the same native math.randomseed API.
    assert_eq!(sequence(Some(-7)), sequence(Some(-7)));
    let ordinary = sequence(None);
    assert_ne!(ordinary, second);
    assert_eq!(ordinary, sequence(None));

    set_default_random_seed(Some(1));
    let existing = ScriptVm::new();
    existing.install_rive_globals().unwrap();
    let math: Table = existing.lua().globals().get("math").unwrap();
    let random: Function = math.get("random").unwrap();
    assert_eq!(
        first,
        std::array::from_fn(|_| random.call::<f64>(()).unwrap())
    );
    set_default_random_seed(Some(42));
    existing.install_rive_globals().unwrap();
    let next: [f64; 8] = std::array::from_fn(|_| random.call::<f64>(()).unwrap());
    set_default_random_seed(Some(1));
    let reference = ScriptVm::new();
    reference.install_rive_globals().unwrap();
    let math: Table = reference.lua().globals().get("math").unwrap();
    let random: Function = math.get("random").unwrap();
    let _: [f64; 8] = std::array::from_fn(|_| random.call::<f64>(()).unwrap());
    assert_eq!(
        next,
        std::array::from_fn(|_| random.call::<f64>(()).unwrap())
    );
}
