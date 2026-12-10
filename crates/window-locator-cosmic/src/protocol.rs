//! The client side of the COSMIC toplevel protocols, generated from the XML in `protocol/`.
//!
//! The crate `cosmic-protocols` (https://github.com/pop-os/cosmic-protocols, MIT) is where these files come
//! from, and this is the way it generates them (its `protocol_macro.rs`). They are kept here because
//! `cosmic-toplevel-info-unstable-v1.xml` is the one of our cosmic-comp patch
//! (`packaging/cosmic/debian/cosmic-comp/patches/` in the apt repository): version 4, with the `pid` event of
//! the toplevel handle, which upstream does not have. `cosmic-workspace-unstable-v1.xml` is upstream's, unchanged;
//! the toplevel protocol refers to it.

macro_rules! wayland_protocol(
    ($path:expr, [$($imports:path),*]) => {
        pub use self::generated::client;

        mod generated {
            #![allow(dead_code,non_camel_case_types,unused_unsafe,unused_variables)]
            #![allow(non_upper_case_globals,non_snake_case,unused_imports)]
            #![allow(missing_docs, clippy::all)]

            pub mod client {
                //! Client-side API of this protocol
                use wayland_client;
                use wayland_client::protocol::*;
                $(use $imports::{client::*};)*

                pub mod __interfaces {
                    use wayland_client::protocol::__interfaces::*;
                    $(use $imports::{client::__interfaces::*};)*
                    wayland_scanner::generate_interfaces!($path);
                }
                use self::__interfaces::*;

                wayland_scanner::generate_client_code!($path);
            }
        }
    }
);

pub mod workspace {
    //! The workspaces (the toplevel protocol refers to its handles).
    pub mod v1 {
        wayland_protocol!("./protocol/cosmic-workspace-unstable-v1.xml", []);
    }
}

pub mod toplevel_info {
    //! Information about the toplevel surfaces: their state, their geometry and, since version 4, their process.
    pub mod v1 {
        wayland_protocol!(
            "./protocol/cosmic-toplevel-info-unstable-v1.xml",
            [
                crate::protocol::workspace::v1,
                wayland_protocols::ext::foreign_toplevel_list::v1,
                wayland_protocols::ext::workspace::v1
            ]
        );
    }
}

#[cfg(test)]
mod tests {
    use super::toplevel_info::v1::client::{zcosmic_toplevel_handle_v1, zcosmic_toplevel_info_v1};
    use wayland_client::Proxy;

    #[test]
    fn the_protocol_is_version_4_and_has_the_pid_event() {
        assert_eq!(
            zcosmic_toplevel_info_v1::ZcosmicToplevelInfoV1::interface().version,
            4
        );
        assert_eq!(
            zcosmic_toplevel_handle_v1::ZcosmicToplevelHandleV1::interface().version,
            4
        );
        assert_eq!(zcosmic_toplevel_handle_v1::EVT_PID_SINCE, 4);
    }
}
