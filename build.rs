fn main() {
    println!("cargo:rerun-if-changed=assets");
    // As an installer it runs from Downloads: DLLs lying around there must not be loaded in place of Windows' own.
    println!("cargo:rustc-link-arg-bins=/DEPENDENTLOADFLAG:0x800");
    let mut r = winresource::WindowsResource::new();
    r.set_icon_with_id("assets/app.ico", "1"); // Exe, title bar, taskbar, tray.
    r.set_icon_with_id("assets/logo.ico", "2"); // Sidebar.
    r.set_icon_with_id("assets/logo-dark.ico", "3"); // Sidebar in light themes.
    r.set("ProductName", "LomaStrap");
    r.set("FileDescription", "LomaStrap");
    r.set_manifest(
        r#"<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
<trustInfo xmlns="urn:schemas-microsoft-com:asm.v3"><security><requestedPrivileges><requestedExecutionLevel level="asInvoker" uiAccess="false"/></requestedPrivileges></security></trustInfo>
<compatibility xmlns="urn:schemas-microsoft-com:compatibility.v1"><application><supportedOS Id="{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}"/></application></compatibility>
<application xmlns="urn:schemas-microsoft-com:asm.v3"><windowsSettings><dpiAwareness xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">PerMonitorV2</dpiAwareness><longPathAware xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">true</longPathAware></windowsSettings></application>
</assembly>"#,
    );
    r.compile().expect("resource compile failed");
}
