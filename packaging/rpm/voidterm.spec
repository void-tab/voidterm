# The desktop entry, icons, licenses, and release binary are staged into SOURCES
# by `cargo xtask package-rpm`, which also passes the workspace version.
%{!?voidterm_version:%global voidterm_version 0.10.6}

Name:           voidterm
Version:        %{voidterm_version}
Release:        1%{?dist}
Summary:        Terminal emulator with Markdown notes, captures, automation, and plugins

License:        GPL-3.0-or-later
URL:            https://github.com/void-tab/voidterm

Source0:        voidterm
Source1:        voidterm.desktop
Source2:        voidterm.svg
Source3:        README.md
Source4:        PlusJakartaSans-OFL.txt
Source5:        JetBrainsMonoNerdFontMono-OFL.txt
Source6:        NerdFonts-LICENSE
Source7:        LICENSE
Source8:        THIRD_PARTY_NOTICES.md
Source9:        AdwaitaMono-LICENSE

# GTK and GPUI load these at runtime rather than linking them.
Requires:       hicolor-icon-theme
Requires:       vulkan-loader
Requires:       libwayland-client
Requires:       libwayland-egl
Requires:       libglvnd-egl
# Children are spawned with TERM=xterm-256color.
Requires:       /usr/share/terminfo/x/xterm-256color

# Desktop integration and optional features the app shells out to.
Recommends:     xdg-utils
Recommends:     libnotify
Recommends:     openssh-clients
Recommends:     (ffmpeg or ffmpeg-free)

%description
voidterm is a GPU terminal emulator with WYSIWYG Markdown notes, captures,
workspace layouts, SSH remotes, and an external-process
plugin host. It installs into the standard binary, application-menu, and icon
directories, so the desktop menu entry is available
without a per-user install step.

%prep

%build
# The payload is the release binary built by `cargo xtask package-rpm`.

%install
install -Dpm 0755 %{SOURCE0} %{buildroot}%{_bindir}/voidterm
install -Dpm 0644 %{SOURCE1} %{buildroot}%{_datadir}/applications/voidterm.desktop
install -Dpm 0644 %{SOURCE2} %{buildroot}%{_datadir}/icons/hicolor/scalable/apps/voidterm.svg
# Raster sizes detected from the build host's hicolor index.theme; the actual
# pixel size of each directory is Size*Scale (so `16x16@2` gets a 32px PNG).
for icon in %{_sourcedir}/icons/*/apps/voidterm.png; do
    [ -f "$icon" ] || continue
    dir=$(basename "$(dirname "$(dirname "$icon")")")
    install -Dpm 0644 "$icon" "%{buildroot}%{_datadir}/icons/hicolor/$dir/apps/voidterm.png"
done
install -Dpm 0644 %{SOURCE3} %{buildroot}%{_docdir}/%{name}/README.md
install -Dpm 0644 %{SOURCE4} %{buildroot}%{_licensedir}/%{name}/PlusJakartaSans-OFL.txt
install -Dpm 0644 %{SOURCE5} %{buildroot}%{_licensedir}/%{name}/JetBrainsMonoNerdFontMono-OFL.txt
install -Dpm 0644 %{SOURCE6} %{buildroot}%{_licensedir}/%{name}/NerdFonts-LICENSE
install -Dpm 0644 %{SOURCE7} %{buildroot}%{_licensedir}/%{name}/LICENSE
install -Dpm 0644 %{SOURCE8} %{buildroot}%{_licensedir}/%{name}/THIRD_PARTY_NOTICES.md
install -Dpm 0644 %{SOURCE9} %{buildroot}%{_licensedir}/%{name}/AdwaitaMono-LICENSE

%files
%{_bindir}/voidterm
%{_datadir}/applications/voidterm.desktop
%{_datadir}/icons/hicolor/scalable/apps/voidterm.svg
%{_datadir}/icons/hicolor/*/apps/voidterm.png
%doc %{_docdir}/%{name}/README.md
%license %{_licensedir}/%{name}/LICENSE
%license %{_licensedir}/%{name}/THIRD_PARTY_NOTICES.md
%license %{_licensedir}/%{name}/PlusJakartaSans-OFL.txt
%license %{_licensedir}/%{name}/JetBrainsMonoNerdFontMono-OFL.txt
%license %{_licensedir}/%{name}/NerdFonts-LICENSE
%license %{_licensedir}/%{name}/AdwaitaMono-LICENSE

%changelog
* Fri Dec 18 2026 voidterm Maintainers - %{version}-%{release}
- Initial RPM package
