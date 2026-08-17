use std::future::Future;
use std::net::SocketAddr;

use mockall::automock;

use cbach_engine::engine::EngineTrait;

use crate::communication::socket_listener::{SocketListener, SocketListenerTrait};
use crate::model::error::ServiceError;

#[automock]
pub trait ServiceTrait {

    /// @summary - Run the service: start serving coordination requests and keep
    /// running until the listener stops.
    ///
    /// @returns - `Ok(())` when the listener stops cleanly, or a [`ServiceError`]
    /// describing why it could not run.
    fn run(&self) -> impl Future<Output = Result<(), ServiceError>>;
}

/// The top-level orchestrator of the program.
///
/// ### Fields
///
/// - `engine`: the coordination engine orchestrated by the service
/// - `socket_listener`: the listener accepting client connections
pub struct Service<E, SL>
where
    E: EngineTrait + 'static,
    SL: SocketListenerTrait<E>,
{
    #[allow(dead_code)]
    engine: E,
    socket_listener: SL,
}

impl<E> Service<E, SocketListener<E>>
where
    E: EngineTrait + Sync + Send + 'static,
{
    /// @summary - Build a service over the given engine.
    ///
    /// @param engine - The coordination engine to serve
    ///
    /// @param addr - The address to bind to (defaults to the listener's default)
    pub fn new(engine: E, addr: Option<SocketAddr>) -> Self {
        let socket_listener = SocketListener::new(engine.clone(), addr);
        Service {
            engine,
            socket_listener,
        }
    }
}

impl<E, SL> ServiceTrait for Service<E, SL>
where
    E: EngineTrait + 'static,
    SL: SocketListenerTrait<E>,
{
    async fn run(&self) -> Result<(), ServiceError> {
        self.socket_listener.listen().await
    }
}


// ===============
// |    TESTS    |
// ===============

#[cfg(test)]
mod tests {
    use super::*;
    use cbach_engine::engine::MockEngineTrait;
    use crate::communication::socket_listener::MockSocketListenerTrait;

    #[test]
    fn new_should_build_a_service_from_an_engine() {
        let mut engine = MockEngineTrait::default();
        // `new` clones the engine to hand a copy to the listener.
        engine.expect_clone().times(1).returning(MockEngineTrait::default);

        let _service = Service::new(engine, Some("127.0.0.1:8080".parse().unwrap()));
    }

    #[tokio::test]
    async fn run_should_delegate_to_the_listener() {
        let engine = MockEngineTrait::default();

        let mut socket_listener = MockSocketListenerTrait::<MockEngineTrait>::default();
        socket_listener
            .expect_listen()
            .times(1)
            .returning(|| Box::pin(async { Ok(()) }));

        let service = Service { engine, socket_listener };
        assert!(service.run().await.is_ok());
    }

    #[tokio::test]
    async fn run_should_return_service_error_when_listener_fails() {
        let engine = MockEngineTrait::default();

        let mut socket_listener = MockSocketListenerTrait::<MockEngineTrait>::default();
        socket_listener
            .expect_listen()
            .times(1)
            .returning(|| Box::pin(async { Err(ServiceError::BindError("boom".to_string())) }));

        let service = Service { engine, socket_listener };
        assert_eq!(
            service.run().await,
            Err(ServiceError::BindError("boom".to_string()))
        );
    }
}
