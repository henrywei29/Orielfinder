use std::path::PathBuf;

#[test]
fn product_icon_uses_the_largest_256_pixel_frame_with_premultiplied_alpha() {
    let path =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets/product-icons/blue.ico");
    let icon = oriel_shell::marked::decode_icon_largest(&path, 1_048_576).unwrap();
    assert_eq!([icon.width, icon.height], [256, 256]);
    assert_eq!(icon.original, [256, 256]);
    assert!(icon
        .pixels
        .as_chunks::<4>()
        .0
        .iter()
        .all(|p| p[..3].iter().all(|c| *c <= p[3])));
    assert!(icon.pixels.as_chunks::<4>().0.iter().any(|p| p[3] == 255));
}
