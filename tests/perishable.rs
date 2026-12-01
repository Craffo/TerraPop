use terrapop::storage::StorageError;
use terrapop::storage::perishable::{
    PartialBatch, PerishableBatch, plan_perishable_prefix, plan_perishable_withdrawal,
};

fn batch(expires_at_tick: u64, wet_kg: f64) -> PerishableBatch {
    PerishableBatch { expires_at_tick, wet_kg }
}

#[test]
fn expires_on_boundary_and_preserves_deadlines_in_transit() {
    let stock = [batch(8, 2.0), batch(10, 4.0), batch(12, 3.0), batch(15, 5.0)];
    let prefix = plan_perishable_prefix(&stock, 10, 4.0).unwrap();
    assert_eq!((prefix.expired, prefix.depleted), (2, 1));
    assert_eq!(prefix.partial, Some(PartialBatch { withdrawn_wet_kg: 1.0, remaining_wet_kg: 4.0 }));
    assert_eq!(stock[prefix.expired + prefix.depleted].expires_at_tick, 15);
    let loading = plan_perishable_withdrawal(&stock, 10, 4.0).unwrap();
    assert_eq!(loading.expired_wet_kg, 6.0);
    assert_eq!(loading.withdrawn, [batch(12, 3.0), batch(15, 1.0)]);
    assert_eq!(loading.remaining, [batch(15, 4.0)]);
    assert_eq!((loading.withdrawn_wet_kg, loading.unmet_wet_kg), (4.0, 0.0));

    let delivery = plan_perishable_withdrawal(&loading.withdrawn, 12, 4.0).unwrap();
    assert_eq!(delivery.expired_wet_kg, 3.0);
    assert_eq!(delivery.withdrawn, [batch(15, 1.0)]);
    assert_eq!(delivery.unmet_wet_kg, 3.0);
    assert_eq!(stock[1], batch(10, 4.0));
}

#[test]
fn prefix_counts_zero_mass_entries_without_shipping_them() {
    let stock = [batch(10, 2.0), batch(11, 0.0), batch(12, 2.0), batch(13, 3.0)];
    let prefix = plan_perishable_prefix(&stock, 10, 3.0).unwrap();
    assert_eq!((prefix.expired, prefix.depleted), (1, 2));
    assert_eq!(prefix.partial, Some(PartialBatch { withdrawn_wet_kg: 1.0, remaining_wet_kg: 2.0 }));
    let owned = plan_perishable_withdrawal(&stock, 10, 3.0).unwrap();
    assert_eq!(owned.withdrawn, [batch(12, 2.0), batch(13, 1.0)]);
    assert_eq!(owned.remaining, [batch(13, 2.0)]);
}

#[test]
fn prefix_stops_at_the_first_partial_and_owned_keeps_roundoff_behavior() {
    let stock = [batch(1, 10384.660134163185), batch(2, 30000.0), batch(3, 0.125)];
    let request = 31910.5110818668;
    let prefix = plan_perishable_prefix(&stock, 0, request).unwrap();
    assert_eq!(prefix.depleted, 1);
    assert!(prefix.partial.is_some());
    assert_eq!(prefix.unmet_wet_kg, 3.637978807091713e-12);
    let owned = plan_perishable_withdrawal(&stock, 0, request).unwrap();
    assert_eq!(owned.withdrawn[2], batch(3, prefix.unmet_wet_kg));
    assert_eq!(owned.unmet_wet_kg, 0.0);
}

#[test]
fn expiry_only_posts_loss_once_after_owner_applies_the_plan() {
    let stock = [batch(2, 1.0), batch(3, 5.0)];
    let first = plan_perishable_withdrawal(&stock, 2, 0.0).unwrap();
    assert_eq!(first.expired_wet_kg, 1.0);
    let next = plan_perishable_withdrawal(&first.remaining, 2, 0.0).unwrap();
    assert_eq!(next.remaining, first.remaining);
    assert_eq!(next.expired_wet_kg, 0.0);
    assert_eq!(next.expired_wet_kg.to_bits(), 0.0f64.to_bits());
}

#[test]
fn rejects_disordered_cohorts_and_invalid_mass() {
    assert_eq!(
        plan_perishable_withdrawal(&[batch(9, 1.0), batch(8, 1.0)], 2, 0.0),
        Err(StorageError::ExpiryOrder),
    );
    assert_eq!(
        plan_perishable_withdrawal(&[batch(3, f64::NAN)], 2, 0.0),
        Err(StorageError::Mass),
    );
    assert_eq!(
        plan_perishable_withdrawal(&[batch(3, f64::MAX)], 2, 1.0),
        Err(StorageError::Mass),
    );
}
