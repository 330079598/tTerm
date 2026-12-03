//! The jump-host route one tab's SSH launch went through.
//!
//! The route is copied from the launch options when the session opens, so the
//! notice that appears once the connection is ready describes the hosts this
//! process actually dialed rather than whatever the profile holds later.

use tterm_core::connections::quick_connect::JumpHostConnection;
use tterm_core::core::session::types::{JumpHostOptions, PtyConnectionOptions};

/// The target and the ordered jump hosts of one SSH launch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JumpHostRouteInfo {
    /// The host the shell runs on.
    pub host: String,
    /// The SSH port of that host; 22 when the launch names none.
    pub port: u16,
    /// The login name on that host.
    pub username: String,
    /// The hops dialed in order before the target.
    pub jump_hosts: Vec<JumpHostConnection>,
}

impl JumpHostRouteInfo {
    /// The route of an SSH launch, or none when it goes through no jump host.
    pub(crate) fn from_options(options: &PtyConnectionOptions) -> Option<Self> {
        if options.connection_type.as_deref() != Some("ssh") || options.jump_hosts.is_empty() {
            return None;
        }
        Some(Self {
            host: options.host.clone().unwrap_or_default(),
            port: options.port.unwrap_or(22),
            username: options.username.clone().unwrap_or_default(),
            jump_hosts: options.jump_hosts.iter().map(hop_from_options).collect(),
        })
    }

    /// `user@host:port`, or `host:port` when the launch names no user.
    pub fn target_label(&self) -> String {
        let host = target_host(&self.host);
        if self.username.is_empty() {
            format!("{host}:{}", self.port)
        } else {
            format!("{}@{host}:{}", self.username, self.port)
        }
    }

    /// The `-J` value: every hop as `user@host:port`, in dialing order.
    pub fn proxy_jump(&self) -> String {
        self.jump_hosts
            .iter()
            .map(hop_label)
            .collect::<Vec<_>>()
            .join(",")
    }

    /// An OpenSSH command that reaches the same target through the same hops.
    pub fn ssh_command(&self) -> String {
        let host = target_host(&self.host);
        let mut arguments = vec!["ssh".to_string(), "-J".to_string(), self.proxy_jump()];
        if self.port != 22 {
            arguments.push("-p".to_string());
            arguments.push(self.port.to_string());
        }
        if self.username.is_empty() {
            arguments.push(host.to_string());
        } else {
            arguments.push(format!("{}@{host}", self.username));
        }
        arguments.join(" ")
    }
}

/// One hop of a route as `user@host:port`.
pub(super) fn hop_label(hop: &JumpHostConnection) -> String {
    if hop.username.is_empty() {
        format!("{}:{}", hop.host, hop.port)
    } else {
        format!("{}@{}:{}", hop.username, hop.host, hop.port)
    }
}

fn hop_from_options(hop: &JumpHostOptions) -> JumpHostConnection {
    JumpHostConnection {
        host: hop.host.clone().unwrap_or_default(),
        port: hop.port.unwrap_or(22),
        username: hop.username.clone().unwrap_or_default(),
        auth_method: hop.auth_method.clone().unwrap_or_default(),
        private_key_path: hop.private_key_path.clone(),
    }
}

fn target_host(host: &str) -> &str {
    if host.is_empty() {
        "unknown-host"
    } else {
        host
    }
}

#[cfg(test)]
mod tests {
    use super::JumpHostRouteInfo;
    use tterm_core::core::session::types::{JumpHostOptions, PtyConnectionOptions};

    fn options() -> PtyConnectionOptions {
        PtyConnectionOptions {
            connection_type: Some("ssh".to_string()),
            host: Some("target.example".to_string()),
            port: Some(2222),
            username: Some("deploy".to_string()),
            jump_hosts: vec![
                JumpHostOptions {
                    host: Some("jump1.example".to_string()),
                    port: None,
                    username: Some("bastion".to_string()),
                    password: None,
                    auth_method: Some("key".to_string()),
                    private_key_path: None,
                    private_key_passphrase: None,
                    certificate_path: None,
                    profile_id: None,
                },
                JumpHostOptions {
                    host: Some("jump2.example".to_string()),
                    port: Some(2200),
                    username: None,
                    password: None,
                    auth_method: Some("password".to_string()),
                    private_key_path: None,
                    private_key_passphrase: None,
                    certificate_path: None,
                    profile_id: None,
                },
            ],
            ..PtyConnectionOptions::default()
        }
    }

    #[test]
    fn a_launch_without_hops_has_no_route() {
        let mut without = options();
        without.jump_hosts.clear();
        assert_eq!(JumpHostRouteInfo::from_options(&without), None);

        let mut local = options();
        local.connection_type = Some("terminal".to_string());
        assert_eq!(JumpHostRouteInfo::from_options(&local), None);
    }

    #[test]
    fn the_route_keeps_the_dialing_order_and_fills_defaults() {
        let route = JumpHostRouteInfo::from_options(&options()).expect("the launch has hops");
        assert_eq!(route.host, "target.example");
        assert_eq!(route.port, 2222);
        assert_eq!(route.username, "deploy");
        assert_eq!(route.jump_hosts[0].port, 22);
        assert_eq!(route.jump_hosts[0].auth_method, "key");
        assert_eq!(route.jump_hosts[1].port, 2200);
        assert!(route.jump_hosts[1].username.is_empty());
    }

    #[test]
    fn the_ssh_command_names_every_hop_and_the_target_port() {
        let route = JumpHostRouteInfo::from_options(&options()).expect("the launch has hops");
        let hop_user = route.jump_hosts[0].username.clone();
        assert_eq!(route.target_label(), "deploy@target.example:2222");
        assert_eq!(
            route.proxy_jump(),
            format!("{hop_user}@jump1.example:22,jump2.example:2200")
        );
        assert_eq!(
            route.ssh_command(),
            format!(
                "ssh -J {hop_user}@jump1.example:22,jump2.example:2200 -p 2222 deploy@target.example"
            )
        );
    }

    #[test]
    fn a_default_port_is_left_out_of_the_command() {
        let mut default_port = options();
        default_port.port = Some(22);
        default_port.username = None;
        let route = JumpHostRouteInfo::from_options(&default_port).expect("the launch has hops");
        let hop_user = route.jump_hosts[0].username.clone();
        assert_eq!(route.target_label(), "target.example:22");
        assert_eq!(
            route.ssh_command(),
            format!("ssh -J {hop_user}@jump1.example:22,jump2.example:2200 target.example")
        );
    }
}
