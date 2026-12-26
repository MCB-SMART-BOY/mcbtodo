#![cfg(all(feature = "interactive", target_os = "linux"))]
use mcbtodo_client::model::Id;
use mcbtodo_client::vault::{Address, Binding, Resolution, Resource, TargetKind};

#[test]
fn a_window_can_own_a_selection_without_borrowing_the_query() {
    fn sendable<T: Send + Sync + Clone>() {}
    sendable::<Resource>();
}

#[test]
fn a_wrong_epoch_never_becomes_a_match() {
    let vault = Id::new_v4();
    let epoch = Id::new_v4();
    let object = Address {
        target: Id::new_v4(),
        binding: Binding {
            vault,
            epoch,
            kind: TargetKind::Resource,
            pin: None,
        },
    };
    assert!(matches!(
        object.check_origin(vault, Id::new_v4()),
        Some(Resolution::EpochChanged)
    ));
    assert!(matches!(
        object.check_origin(Id::new_v4(), epoch),
        Some(Resolution::OtherVault)
    ));
    assert!(object.check_origin(vault, epoch).is_none());
}
