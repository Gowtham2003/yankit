# What building the package needs; used by build.sh.
ARG BASE
FROM $BASE
RUN apt-get update && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
      build-essential ca-certificates dbus-daemon debhelper libssl-dev lintian pkgconf \
      qt6-base-dev qt6-declarative-dev rustup \
    && rm -rf /var/lib/apt/lists/*
# D-Bus, used by the tests, only talks to users it knows.
ARG UID
RUN getent passwd "$UID" || useradd -u "$UID" builder
