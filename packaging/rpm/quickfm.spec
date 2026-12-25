Name:           quickfm
Version:        1.0.0
Release:        1%{?dist}
Summary:        Modern, clean-room, blazing-fast Rust desktop file manager
License:        Unlicense
URL:            https://github.com/morebrackets/quickfm
Source0:        %{url}/archive/refs/tags/v%{version}/%{name}-%{version}.tar.gz

BuildRequires:  cargo
BuildRequires:  rust
Recommends:     udisks2
Recommends:     gvfs

%description
QuickFM is a modern, clean-room, blazing-fast Rust desktop file manager built
with Iced 0.14.

%prep
%autosetup

%build
cargo build --release --locked -p quickfm

%install
install -Dm755 target/release/quickfm %{buildroot}%{_bindir}/quickfm
install -Dm644 packaging/org.morebrackets.QuickFM.desktop %{buildroot}%{_datadir}/applications/org.morebrackets.QuickFM.desktop
install -Dm644 packaging/org.morebrackets.QuickFM.svg %{buildroot}%{_datadir}/icons/hicolor/scalable/apps/org.morebrackets.QuickFM.svg
install -Dm644 packaging/org.morebrackets.QuickFM.metainfo.xml %{buildroot}%{_datadir}/metainfo/org.morebrackets.QuickFM.metainfo.xml
install -Dm644 packaging/quickfm.1 %{buildroot}%{_mandir}/man1/quickfm.1

%files
%license LICENSE
%doc README.md ARCHITECTURE.md
%{_bindir}/quickfm
%{_datadir}/applications/org.morebrackets.QuickFM.desktop
%{_datadir}/icons/hicolor/scalable/apps/org.morebrackets.QuickFM.svg
%{_datadir}/metainfo/org.morebrackets.QuickFM.metainfo.xml
%{_mandir}/man1/quickfm.1
