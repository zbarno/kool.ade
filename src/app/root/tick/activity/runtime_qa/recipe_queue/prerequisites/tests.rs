use super::dependencies::system_packages_for_requirements;

#[test]
fn recipe_tool_ids_map_to_sorted_bounded_debian_package_requests() {
    let tools = [
        "python".into(),
        "node".into(),
        "python3".into(),
        "go".into(),
    ];
    assert_eq!(
        system_packages_for_requirements(&tools).unwrap(),
        ["golang-go", "nodejs", "python-is-python3", "python3"]
    );
    assert_eq!(
        system_packages_for_requirements(&["node".into(), "nodejs".into()]).unwrap(),
        ["nodejs"]
    );
    assert_eq!(
        system_packages_for_requirements(&["xvfb-run".into(), "xauth".into()]).unwrap(),
        [
            "libegl-mesa0",
            "libegl1",
            "libgl1-mesa-dri",
            "libvulkan1",
            "libx11-xcb1",
            "libxcursor1",
            "libxi6",
            "libxkbcommon-x11-0",
            "libxrandr2",
            "mesa-vulkan-drivers",
            "xauth",
            "xvfb"
        ]
    );
    assert_eq!(
        system_packages_for_requirements(&["xvfb-run".into()]).unwrap(),
        ["xvfb"]
    );
    assert_eq!(
        system_packages_for_requirements(&["xauth".into()]).unwrap(),
        ["xauth"]
    );
    assert!(system_packages_for_requirements(&["dotnet".into()]).is_err());
    assert!(system_packages_for_requirements(&["../escape".into()]).is_err());
}
