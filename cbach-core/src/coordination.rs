use std::future::Future;

use crate::model::{
    action::Action,
    media::Media,
    term::Leaf,
    coordination_error::CoordinationError
};

pub trait Coordination {

    fn execute(
        &self,
        action: Action,
    ) -> impl Future<Output = Result<Media, CoordinationError>> + Send;

    /// Add one occurrence of media to the default blackboard.
    fn tell(&self, media: Media) -> impl Future<Output = Result<Media, CoordinationError>> + Send {
        self.execute(Action::tell(media))
    }

    /// Check that media is present, suspending until so.
    fn ask(&self, media: Media) -> impl Future<Output = Result<Media, CoordinationError>> + Send {
        self.execute(Action::ask(media))
    }

    /// Check that media is absent, suspending until so.
    fn nask(&self, media: Media) -> impl Future<Output = Result<Media, CoordinationError>> + Send {
        self.execute(Action::nask(media))
    }

    /// Remove one occurrence of media, suspending until one is available.
    fn get(&self, media: Media) -> impl Future<Output = Result<Media, CoordinationError>> + Send {
        self.execute(Action::get(media))
    }

    /// Add one occurrence of media to the blackboard named by location.
    fn tell_at(
        &self,
        media: Media,
        location: Leaf,
    ) -> impl Future<Output = Result<Media, CoordinationError>> + Send {
        self.execute(Action::tell_at(media, location))
    }

    /// Check that media is present on the blackboard named by location.
    fn ask_at(
        &self,
        media: Media,
        location: Leaf,
    ) -> impl Future<Output = Result<Media, CoordinationError>> + Send {
        self.execute(Action::ask_at(media, location))
    }

    /// Check that media is absent from the blackboard named by location.
    fn nask_at(
        &self,
        media: Media,
        location: Leaf,
    ) -> impl Future<Output = Result<Media, CoordinationError>> + Send {
        self.execute(Action::nask_at(media, location))
    }

    /// Remove one occurrence of media from the blackboard named by location.
    fn get_at(
        &self,
        media: Media,
        location: Leaf,
    ) -> impl Future<Output = Result<Media, CoordinationError>> + Send {
        self.execute(Action::get_at(media, location))
    }
}
