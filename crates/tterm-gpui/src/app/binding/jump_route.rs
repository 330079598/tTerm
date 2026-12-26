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
        self.build_ssh_command(false)
    }

    /// A verbose OpenSSH command (`ssh -v`) for diagnosing jump-host handshakes
    /// and routing issues from a local terminal.
    pub fn ssh_debug_command(&self) -> String {
        self.build_ssh_command(true)
    }

    /// An `scp -J` upload template for staging or copying files to the target
    /// through the same jump hosts.
    pub fn scp_command(&self) -> String {
        let mut arguments = vec!["scp".to_string(), "-J".to_string(), self.proxy_jump()];
        if self.port != 22 {
            arguments.push("-P".to_string());
            arguments.push(self.port.to_string());
        }
        arguments.push("<local-file>".to_string());
        arguments.push(format!("{}:/tmp/", self.target_spec()));
        arguments.join(" ")
    }

    /// An `rsync` template over `ssh -J` for syncing files or directories
    /// through the same jump hosts.
    pub fn rsync_command(&self) -> String {
        let mut ssh_parts = vec!["ssh".to_string(), "-J".to_string(), self.proxy_jump()];
        if self.port != 22 {
            ssh_parts.push("-p".to_string());
            ssh_parts.push(self.port.to_string());
        }
        format!(
            "rsync -avz -e \"{}\" <local-path> {}:/tmp/",
            ssh_parts.join(" "),
            self.target_spec()
        )
    }

    /// One-line summary of every hop in dialing order followed by the target.
    pub fn route_chain_summary(&self) -> String {
        let mut parts: Vec<String> = self.jump_hosts.iter().map(hop_label).collect();
        parts.push(self.target_label());
        parts.join(" → ")
    }

    fn build_ssh_command(&self, verbose: bool) -> String {
        let mut arguments = vec!["ssh".to_string()];
        if verbose {
            arguments.push("-v".to_string());
        }
        arguments.push("-J".to_string());
        arguments.push(self.proxy_jump());
        if self.port != 22 {
            arguments.push("-p".to_string());
            arguments.push(self.port.to_string());
        }
        arguments.push(self.target_spec());
        arguments.join(" ")
    }

    fn target_spec(&self) -> String {
        let host = target_host(&self.host);
        if self.username.is_empty() {
            host.to_string()
        } else {
            format!("{}@{host}", self.username)
        }
    }
}

/// One hop of a route as `user@host:port`, or `host:port` when it names no user.
pub fn hop_endpoint(hop: &JumpHostConnection) -> String {
    hop_label(hop)
}

/// Builds SSH connection options targeting jump host `hop_index` of `source`.
///
/// Earlier hops (`0..hop_index`) remain in `jump_hosts`, and the source proxy
/// is kept so multi-hop jump hosts remain reachable and reuse the SSH pool.
pub fn hop_connection_options(
    source: &PtyConnectionOptions,
    hop_index: usize,
) -> Option<PtyConnectionOptions> {
    let hop = source.jump_hosts.get(hop_index)?;
    let host = hop
        .host
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())?
        .to_string();
    let username = hop
        .username
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string);
    let profile_name = match &username {
        Some(user) => format!("{user}@{host}"),
        None => host.clone(),
    };
    let auth_method = hop
        .auth_method
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .or_else(|| Some("auto".to_string()));
    Some(PtyConnectionOptions {
        connection_type: Some("ssh".to_string()),
        profile_id: hop.profile_id.clone(),
        profile_name: Some(profile_name),
        host: Some(host),
        port: Some(hop.port.unwrap_or(22)),
        username,
        password: hop.password.clone(),
        auth_method,
        private_key_path: hop.private_key_path.clone(),
        private_key_passphrase: hop.private_key_passphrase.clone(),
        certificate_path: hop.certificate_path.clone(),
        jump_hosts: source.jump_hosts[..hop_index].to_vec(),
        proxy: source.proxy.clone(),
        keepalive_interval_secs: source.keepalive_interval_secs,
        keepalive_count_max: source.keepalive_count_max,
        agent_forward: source.agent_forward,
        ..PtyConnectionOptions::default()
    })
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
    use super::{JumpHostRouteInfo, hop_connection_options};
    use tterm_core::core::session::types::{JumpHostOptions, PtyConnectionOptions};
    use tterm_core::proxy::ProxyChoice;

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

    #[test]
    fn troubleshooting_and_file_transfer_commands_follow_the_route() {
        let route = JumpHostRouteInfo::from_options(&options()).expect("the launch has hops");
        assert_eq!(
            route.route_chain_summary(),
            "bastion@jump1.example:22 → jump2.example:2200 → deploy@target.example:2222"
        );
        assert_eq!(
            route.ssh_debug_command(),
            "ssh -v -J bastion@jump1.example:22,jump2.example:2200 -p 2222 deploy@target.example"
        );
        assert_eq!(
            route.scp_command(),
            "scp -J bastion@jump1.example:22,jump2.example:2200 -P 2222 <local-file> deploy@target.example:/tmp/"
        );
        assert_eq!(
            route.rsync_command(),
            "rsync -avz -e \"ssh -J bastion@jump1.example:22,jump2.example:2200 -p 2222\" <local-path> deploy@target.example:/tmp/"
        );
    }

    #[test]
    fn hop_connection_options_keep_preceding_hops_and_proxy() {
        let mut source = options();
        source.proxy = ProxyChoice::Direct;
        source.agent_forward = true;

        let first = hop_connection_options(&source, 0).expect("first hop options");
        assert_eq!(first.connection_type.as_deref(), Some("ssh"));
        assert_eq!(first.host.as_deref(), Some("jump1.example"));
        assert_eq!(first.port, Some(22));
        assert_eq!(first.username.as_deref(), Some("bastion"));
        assert_eq!(first.profile_name.as_deref(), Some("bastion@jump1.example"));
        assert_eq!(first.auth_method.as_deref(), Some("key"));
        assert!(first.jump_hosts.is_empty());
        assert_eq!(first.proxy, ProxyChoice::Direct);
        assert!(first.agent_forward);

        let second = hop_connection_options(&source, 1).expect("second hop options");
        assert_eq!(second.host.as_deref(), Some("jump2.example"));
        assert_eq!(second.port, Some(2200));
        assert_eq!(second.username, None);
        assert_eq!(second.profile_name.as_deref(), Some("jump2.example"));
        assert_eq!(second.jump_hosts.len(), 1);
        assert_eq!(second.jump_hosts[0].host.as_deref(), Some("jump1.example"));
        assert!(hop_connection_options(&source, 2).is_none());
    }
}
