//! What a test says of microVM builds (GW-I-745 to GW-I-750); only with the `testing` feature.
use super::Gateway;

impl Gateway {
    /// Marks the microVM file system of the image pinned as `image` as being built, or ends that build, well or not, as
    /// a real build does (GW-I-745): for tests, whose engine builds none.
    pub fn microvm_build(&self, image: &str, build: crate::environments::MicrovmBuild) {
        crate::environments::rootfs_builds::mark(&self.state, image, build);
    }

    /// The gateway looks which microVM file systems are missing, from now until the answer is dropped, as at its start
    /// (GW-I-746): for tests.
    #[must_use]
    pub fn microvm_look(&self) -> impl Send + use<> {
        crate::environments::rootfs_builds::look(&self.state)
    }
}
