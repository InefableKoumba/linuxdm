Name:           linuxdm
Version:        1.0.0
Release:        1%{?dist}
Summary:        Multi-connection download manager for Linux with browser integration

License:        MIT OR Apache-2.0
URL:            https://github.com/linuxdm/linuxdm
Source0:        %{name}-%{version}.tar.gz

BuildRequires:  cargo rust nodejs npm webkit2gtk4.1-devel gtk3-devel dbus-devel
Requires:       webkit2gtk4.1 gtk3 dbus-libs
Recommends:     ffmpeg
Suggests:       yt-dlp

%description
LinuxDM is a fast native Linux download manager featuring dynamic segmentation,
crash-safe SQLite resuming, queues, schedules, speed limiting, system tray
integration, and a Manifest V3 browser extension.

%prep
%autosetup

%build
(cd app && npm ci && npm run build)
cargo build --release --workspace

%install
install -Dm0755 target/release/linuxdm-app %{buildroot}%{_bindir}/linuxdm-app
install -Dm0755 target/release/linuxdm %{buildroot}%{_bindir}/linuxdm
install -Dm0755 target/release/linuxdm-host %{buildroot}%{_bindir}/linuxdm-host
install -Dm0644 packaging/linuxdm.desktop %{buildroot}%{_datadir}/applications/linuxdm.desktop
install -Dm0644 app/src-tauri/icons/128x128.png %{buildroot}%{_datadir}/icons/hicolor/128x128/apps/linuxdm.png
install -Dm0644 packaging/native-messaging/com.linuxdm.host.chromium.json %{buildroot}/etc/opt/chrome/native-messaging-hosts/com.linuxdm.host.json
install -Dm0644 packaging/native-messaging/com.linuxdm.host.chromium.json %{buildroot}/etc/chromium/native-messaging-hosts/com.linuxdm.host.json
install -Dm0644 packaging/native-messaging/com.linuxdm.host.chromium.json %{buildroot}/etc/opt/edge/native-messaging-hosts/com.linuxdm.host.json
install -Dm0644 packaging/native-messaging/com.linuxdm.host.firefox.json %{buildroot}%{_libdir}/mozilla/native-messaging-hosts/com.linuxdm.host.json

%files
%{_bindir}/linuxdm-app
%{_bindir}/linuxdm
%{_bindir}/linuxdm-host
%{_datadir}/applications/linuxdm.desktop
%{_datadir}/icons/hicolor/128x128/apps/linuxdm.png
/etc/opt/chrome/native-messaging-hosts/com.linuxdm.host.json
/etc/chromium/native-messaging-hosts/com.linuxdm.host.json
/etc/opt/edge/native-messaging-hosts/com.linuxdm.host.json
%{_libdir}/mozilla/native-messaging-hosts/com.linuxdm.host.json

%changelog
* Thu Dec 10 2026 LinuxDM Contributors - 1.0.0-1
- Initial v1.0.0 release
