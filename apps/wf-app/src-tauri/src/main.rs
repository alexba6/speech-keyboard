fn main() {
    wf_app_lib::force_x11_backend_if_wayland();
    wf_app_lib::run()
}
