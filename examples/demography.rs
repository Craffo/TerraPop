use terrapop::demography::{
    AgeMigration, AgePopulation, AnnualRates, MODEL_VERSION, PopulationError, advance_population_year,
};

fn main() -> Result<(), PopulationError> {
    let mut ages = vec![0.0; 66];
    ages[24] = 20.0;
    ages[65] = 5.0;
    let before = AgePopulation { model_version: MODEL_VERSION, year: 1, age_counts: ages };
    let mut rates = [AnnualRates::default(); 66];
    rates[24] = AnnualRates { death_probability: 0.0, births_per_person_year: 0.1 };
    rates[65].death_probability = 0.2;
    let year = advance_population_year(&before, &rates, &[AgeMigration::default(); 66])?;
    println!("model,year,expected_population,expected_births,expected_deaths");
    println!("{},{},{},{},{}", MODEL_VERSION, year.after.year, year.after.age_counts.iter().sum::<f64>(),
        year.births, year.deaths_by_opening_age.iter().sum::<f64>());
    Ok(())
}
