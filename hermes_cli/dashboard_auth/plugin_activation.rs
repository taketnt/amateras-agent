pub fn activation_route(method: &str, path: &str, origin: Option<&str>) -> bool {
    method == "POST" && path == "/api/dashboard/agent-plugins/activate" && origin.is_none()
}
