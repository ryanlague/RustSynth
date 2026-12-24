//! Prepare and release the network used by a figurine session.
use std::{io, time::Duration};

pub(crate) trait NetworkProvider {
    fn name(&self) -> &'static str {
        "existing"
    }
    /// Only managed networks retry interrupted bandmate connections.
    fn retry_delay(&self) -> Option<Duration> {
        None
    }
    fn init_network(&mut self) -> io::Result<()>;
    fn join_network(&mut self) -> io::Result<()>;
    fn disconnect(&mut self) -> io::Result<()>;
}

pub(crate) struct ExistingNetwork;

impl NetworkProvider for ExistingNetwork {
    fn init_network(&mut self) -> io::Result<()> {
        Ok(())
    }

    fn join_network(&mut self) -> io::Result<()> {
        Ok(())
    }

    fn disconnect(&mut self) -> io::Result<()> {
        Ok(())
    }
}
