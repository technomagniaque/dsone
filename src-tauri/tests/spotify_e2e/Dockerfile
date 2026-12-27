# Everything the Spotify end-to-end test needs, and nothing of the host: the
# test never touches a real sound card, session or configuration.
FROM archlinux:latest
# webkitgtk-6.0 is only there for WebKitWebDriver, which also drives the
# webkit2gtk-4.1 window of dsone (same version).
RUN pacman -Syu --noconfirm --needed \
    base-devel clang rust nodejs npm git openssl \
    webkit2gtk-4.1 webkitgtk-6.0 gtk3 libayatana-appindicator librsvg libsecret \
    gstreamer gst-plugins-base gst-plugins-good gst-plugins-bad gst-libav gst-plugin-pipewire \
    pipewire pipewire-audio pipewire-pulse libpipewire wireplumber alsa-lib alsa-utils \
    dbus xorg-server-xvfb noto-fonts xdg-utils \
    python python-numpy python-websockets \
    && npm install -g pnpm@11.1.3 \
    && useradd -m -u 1000 tester
USER tester
