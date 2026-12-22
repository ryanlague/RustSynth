use std::io;

pub(crate) trait NetworkManager {
    fn init_network(&self) -> io::Result<()>;
    fn join_network(&self) -> io::Result<()>;
    fn disconnect(&self) -> io::Result<()>;
}

pub(crate) struct ExistingNetwork;

impl NetworkManager for ExistingNetwork {
    fn init_network(&self) -> io::Result<()> {
        Ok(())
    }

    fn join_network(&self) -> io::Result<()> {
        Ok(())
    }

    fn disconnect(&self) -> io::Result<()> {
        Ok(())
    }
}
