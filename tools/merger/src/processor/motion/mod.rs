use crate::processor::context::Context;
use crate::processor::{Processor, Result};
use crate::should_run;
use rslib::config::Config;

pub fn process(config: &Config, filters: &[Processor], context: &Context) -> Result<()> {
    should_run!(filters, Processor::MotionValues);

    todo!()
}

struct AttackData {
    index: u32,
    damage: f32,
}
