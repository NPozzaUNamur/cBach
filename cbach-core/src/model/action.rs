use std::fmt;

use crate::model::{media::Media, term::Leaf, time::TimeSpec};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Primitive {
    Tell,
    Ask,
    Nask,
    Get,
}

impl Primitive {

    pub fn keyword(&self) -> &'static str {
        match self {
            Primitive::Tell => "tell",
            Primitive::Ask => "ask",
            Primitive::Nask => "nask",
            Primitive::Get => "get",
        }
    }

    pub fn binds(&self) -> bool {
        matches!(self, Primitive::Ask | Primitive::Get)
    }
}

impl fmt::Display for Primitive {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.keyword())
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Action {
    pub primitive: Primitive,
    pub media: Media,
    pub location: Option<Leaf>,
    pub timing: Option<TimeSpec>,
    pub multiplicity: u32,
}

impl Action {

    pub fn new(primitive: Primitive, media: Media) -> Self {
        Self { primitive, media, location: None, timing: None, multiplicity: 1 }
    }

    pub fn located(primitive: Primitive, media: Media, location: Leaf) -> Self {
        Self { primitive, media, location: Some(location), timing: None, multiplicity: 1 }
    }

    pub fn timed(mut self, timing: TimeSpec) -> Self {
        self.timing = Some(timing);
        self
    }

    pub fn dense(mut self, multiplicity: u32) -> Self {
        self.multiplicity = multiplicity;
        self
    }

    pub fn tell(media: Media) -> Self {
        Self::new(Primitive::Tell, media)
    }

    pub fn ask(media: Media) -> Self {
        Self::new(Primitive::Ask, media)
    }

    pub fn nask(media: Media) -> Self {
        Self::new(Primitive::Nask, media)
    }

    pub fn get(media: Media) -> Self {
        Self::new(Primitive::Get, media)
    }

    pub fn tell_at(media: Media, location: Leaf) -> Self {
        Self::located(Primitive::Tell, media, location)
    }

    pub fn ask_at(media: Media, location: Leaf) -> Self {
        Self::located(Primitive::Ask, media, location)
    }

    pub fn nask_at(media: Media, location: Leaf) -> Self {
        Self::located(Primitive::Nask, media, location)
    }

    pub fn get_at(media: Media, location: Leaf) -> Self {
        Self::located(Primitive::Get, media, location)
    }
}

impl fmt::Display for Action {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.primitive)?;
        if let Some(timing) = &self.timing {
            write!(f, "{{{timing}}}")?;
        }
        write!(f, "({}", self.media)?;
        if self.multiplicity != 1 {
            write!(f, "[{}]", self.multiplicity)?;
        }
        write!(f, ")")?;
        if let Some(location) = &self.location {
            write!(f, "@{location}")?;
        }
        Ok(())
    }
}

/// ===============
/// |    TESTS    |
/// ===============

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn action_should_render_each_primitive_as_string() {
        assert_eq!(Action::tell("t".into()).to_string(), "tell(t)");
        assert_eq!(Action::ask("t".into()).to_string(), "ask(t)");
        assert_eq!(Action::nask("t".into()).to_string(), "nask(t)");
        assert_eq!(Action::get("t".into()).to_string(), "get(t)");
    }

    #[test]
    fn action_should_render_its_location_when_set() {
        assert_eq!(
            Action::tell_at("t".into(), Leaf::atom("zone_a")).to_string(),
            "tell(t)@zone_a"
        );
        assert_eq!(Action::get_at("t".into(), Leaf::var("bb")).to_string(), "get(t)@?bb");
    }

    #[test]
    fn action_should_default_to_no_location() {
        assert_eq!(Action::tell("t".into()).location, None);
        assert_eq!(Action::ask("t".into()).location, None);
        assert_eq!(Action::nask("t".into()).location, None);
        assert_eq!(Action::get("t".into()).location, None);
    }

    #[test]
    fn action_should_default_to_no_timing() {
        assert_eq!(Action::tell("t".into()).timing, None);
        assert_eq!(Action::ask_at("t".into(), Leaf::atom("zone_a")).timing, None);
    }

    #[test]
    fn action_should_default_to_multiplicity_one() {
        assert_eq!(Action::tell("t".into()).multiplicity, 1);
        assert_eq!(Action::get("t".into()).multiplicity, 1);
    }

    #[test]
    fn dense_should_attach_a_multiplicity() {
        assert_eq!(Action::get("t".into()).dense(3).multiplicity, 3);
    }

    #[test]
    fn action_should_render_a_multiplicity_after_the_term() {
        assert_eq!(Action::get("t".into()).dense(3).to_string(), "get(t[3])");
        // multiplicity 1 is the plain form — no bracket.
        assert_eq!(Action::get("t".into()).dense(1).to_string(), "get(t)");
    }

    #[test]
    fn action_should_render_timing_multiplicity_and_location_together() {
        assert_eq!(
            Action::get_at("t".into(), Leaf::atom("zone_a"))
                .timed(TimeSpec::millis(5_000))
                .dense(3)
                .to_string(),
            "get{5000ms}(t[3])@zone_a"
        );
    }

    #[test]
    fn action_should_not_be_equal_across_multiplicities() {
        assert_ne!(Action::get("t".into()), Action::get("t".into()).dense(2));
    }

    #[test]
    fn timed_should_attach_a_time_budget() {
        let action = Action::get("t".into()).timed(TimeSpec::millis(5_000));
        assert_eq!(action.timing, Some(TimeSpec::millis(5_000)));
    }

    #[test]
    fn action_should_render_timing_before_the_term_and_location_after() {
        assert_eq!(
            Action::tell("t".into()).timed(TimeSpec::millis(5_000)).to_string(),
            "tell{5000ms}(t)"
        );
        assert_eq!(
            Action::get_at("t".into(), Leaf::atom("zone_a"))
                .timed(TimeSpec::var("d"))
                .to_string(),
            "get{?d}(t)@zone_a"
        );
    }

    #[test]
    fn action_should_not_be_equal_across_timings() {
        assert_ne!(
            Action::tell("t".into()),
            Action::tell("t".into()).timed(TimeSpec::millis(1))
        );
        assert_ne!(
            Action::tell("t".into()).timed(TimeSpec::millis(1)),
            Action::tell("t".into()).timed(TimeSpec::millis(2))
        );
    }

    #[test]
    fn action_should_carry_the_location_it_was_built_with() {
        assert_eq!(
            Action::ask_at("t".into(), Leaf::atom("zone_a")).location,
            Some(Leaf::atom("zone_a"))
        );
        assert_eq!(
            Action::nask_at("t".into(), Leaf::atom("zone_a")).location,
            Some(Leaf::atom("zone_a"))
        );
    }

    #[test]
    fn action_should_not_be_equal_across_primitives() {
        assert_ne!(Action::tell("t".into()), Action::ask("t".into()));
    }

    #[test]
    fn action_should_not_be_equal_across_locations() {
        assert_ne!(Action::tell("t".into()), Action::tell_at("t".into(), Leaf::atom("zone_a")));
        assert_ne!(
            Action::tell_at("t".into(), Leaf::atom("zone_a")),
            Action::tell_at("t".into(), Leaf::atom("zone_b"))
        );
    }

    #[test]
    fn primitive_should_bind_only_for_ask_and_get() {
        assert!(Primitive::Ask.binds());
        assert!(Primitive::Get.binds());
        assert!(!Primitive::Tell.binds());
        assert!(!Primitive::Nask.binds());
    }

    #[test]
    fn primitive_should_render_its_keyword() {
        assert_eq!(Primitive::Tell.to_string(), "tell");
        assert_eq!(Primitive::Ask.to_string(), "ask");
        assert_eq!(Primitive::Nask.to_string(), "nask");
        assert_eq!(Primitive::Get.to_string(), "get");
    }
}
