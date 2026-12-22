"""deploy/pull-images.sh's output, as it printed it for 18.0.0, for the installer's scripted host."""
EXPORTS = (
    "== 10:00:00 pulling ghcr.io/tensorquay/tensorquay-agent-runtime:18.1.0\n"
    "== 10:00:01 pulling ghcr.io/tensorquay/tensorquay-agent-gateway:18.1.0\n"
    "== 10:00:01 pulling ghcr.io/tensorquay/tensorquay-agent-web:18.1.0\n"
    "== 10:00:01 done. For step 1:\n"
    "export TQA_RUNTIME_IMAGE='sha256:" + "a" * 64 + "'\n"
    "export TQA_GATEWAY_IMAGE='ghcr.io/tensorquay/tensorquay-agent-gateway@sha256:" + "b" * 64 + "'\n"
    "export TQA_WEB_IMAGE='ghcr.io/tensorquay/tensorquay-agent-web@sha256:" + "c" * 64 + "'\n"
)
