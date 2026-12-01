use terrapop::{HarvestInput, allocate_harvest};

fn main() -> Result<(), terrapop::HarvestError> {
    let harvest = allocate_harvest(HarvestInput {
        cleaned_kg: 96.0,
        loss_fraction: 0.125,
        seed_needed_kg: 12.0,
        food_room_kg: 64.0,
    })?;

    println!("Handling loss: {:.1} kg", harvest.handling_loss_kg);
    println!("Reserved seed: {:.1} kg", harvest.reserved_seed_kg);
    println!("Stored food: {:.1} kg", harvest.stored_food_kg);
    println!("Overflow: {:.1} kg", harvest.overflow_kg);
    Ok(())
}
