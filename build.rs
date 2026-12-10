fn main() {
    println!("cargo:rerun-if-changed=assets/herolapse.ico");

    #[cfg(windows)]
    {
        let mut res = winres::WindowsResource::new();
        res.set_icon("assets/herolapse.ico");
        res.set("ProductName", "Herolapse Studio");
        res.set("FileDescription", "Herolapse Studio");
        res.compile()
            .expect("failed to compile Windows icon resource");
    }
}
