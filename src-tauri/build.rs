fn main() {
    // 用自定义应用清单在默认的 Common Controls 依赖之外声明 requireAdministrator。
    //
    // 为什么需要管理员权限：全局热键由 RegisterHotKey 注册，而提权进程（例如 Argus
    // 这类以管理员身份运行的前台窗口）位于前台时，系统不会把热键投递给普通权限的
    // 注册者（UIPI 完整性级别限制），表现为「焦点在提权应用里时按 F1 毫无反应」。
    // 与提权前台同级后热键恢复投递。
    //
    // 清单文件本身必须保持纯 ASCII：SxS 读取清单资源时不会按 UTF-8 解析注释里的
    // 非 ASCII 字节，会报「指令清单……第 1 行出现错误。无效的 Xml 语法」。
    let windows = tauri_build::WindowsAttributes::new().app_manifest(include_str!("app.manifest"));
    let attributes = tauri_build::Attributes::new().windows_attributes(windows);
    tauri_build::try_build(attributes).expect("tauri-build 失败");
}
