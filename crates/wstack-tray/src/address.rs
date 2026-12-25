use std::net::{IpAddr, Ipv4Addr, UdpSocket};

/// The address that this computer has in the network by which it reaches others, for the page as
/// other computers open it. Ask at each use: it changes while the icon is there.
pub fn own_address() -> Option<IpAddr> {
    // Nothing is sent: the system only chooses the way there.
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
    socket.connect((Ipv4Addr::new(192, 0, 2, 1), 9)).ok()?;
    let address = socket.local_addr().ok()?.ip();
    (!address.is_unspecified()).then_some(address)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_is_one_of_this_computer_and_not_only_for_itself() {
        let address = own_address().unwrap();
        UdpSocket::bind((address, 0)).unwrap();
        assert!(!address.is_loopback());
    }
}
