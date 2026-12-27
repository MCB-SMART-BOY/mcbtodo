use jni::{
    JNIEnv,
    errors::Result,
    objects::{
        JObject,
        JValueGen::{Float, Int, Object},
    },
};

// The same density-independent geometry is used by the emulator's caption and
// button locator. The four equal-width buttons have no editable content.
pub(super) fn panel<'local>(
    env: &mut JNIEnv<'local>,
    service: &JObject,
) -> Result<JObject<'local>> {
    let resources = env
        .call_method(
            service,
            "getResources",
            "()Landroid/content/res/Resources;",
            &[],
        )?
        .l()?;
    let metrics = env
        .call_method(
            resources,
            "getDisplayMetrics",
            "()Landroid/util/DisplayMetrics;",
            &[],
        )?
        .l()?;
    let density = env.get_field(metrics, "density", "F")?.f()?;
    let dp = |value: f32| Int((value * density).round() as i32);
    let context = "(Landroid/content/Context;)V";
    let parent = env.new_object("android/widget/LinearLayout", context, &[Object(service)])?;
    env.call_method(&parent, "setOrientation", "(I)V", &[Int(1)])?;
    env.call_method(
        &parent,
        "setBackgroundColor",
        "(I)V",
        &[Int(0xffe8ebf5u32 as i32)],
    )?;
    // The test display's three-button navigation covers its bottom 48 dp.
    // Leave the entire button and an additional 8 dp above that inset.
    env.call_method(
        &parent,
        "setPadding",
        "(IIII)V",
        &[dp(6.), dp(5.), dp(6.), dp(56.)],
    )?;

    let title = env.new_object("android/widget/TextView", context, &[Object(service)])?;
    let caption = env.new_string("仅限 mcbtodo · 安卓排程验证 · 加号附带 🙂")?;
    env.call_method(
        &title,
        "setText",
        "(Ljava/lang/CharSequence;)V",
        &[Object(&caption)],
    )?;
    env.call_method(&title, "setTextColor", "(I)V", &[Int(0xff24314eu32 as i32)])?;
    env.call_method(&title, "setGravity", "(I)V", &[Int(17)])?;
    env.call_method(&title, "setTextSize", "(F)V", &[Float(13.)])?;
    let add_child = "(Landroid/view/View;II)V";
    env.call_method(
        &parent,
        "addView",
        add_child,
        &[Object(&title), Int(-1), dp(30.)],
    )?;
    let row = env.new_object("android/widget/LinearLayout", context, &[Object(service)])?;
    env.call_method(
        &parent,
        "addView",
        add_child,
        &[Object(&row), Int(-1), dp(60.)],
    )?;
    for (index, key) in super::KEYS.iter().enumerate() {
        let button = env.new_object("android/widget/Button", context, &[Object(service)])?;
        let label = env.new_string(key.label)?;
        env.call_method(&button, "setId", "(I)V", &[Int(index as i32 + 1)])?;
        env.call_method(
            &button,
            "setText",
            "(Ljava/lang/CharSequence;)V",
            &[Object(&label)],
        )?;
        env.call_method(&button, "setTextSize", "(F)V", &[Float(14.)])?;
        env.call_method(&button, "setPadding", "(IIII)V", &[Int(0); 4])?;
        env.call_method(
            &button,
            "setOnClickListener",
            "(Landroid/view/View$OnClickListener;)V",
            &[Object(service)],
        )?;
        let params = env.new_object(
            "android/widget/LinearLayout$LayoutParams",
            "(IIF)V",
            &[Int(0), Int(-1), Float(1.)],
        )?;
        env.call_method(
            &row,
            "addView",
            "(Landroid/view/View;Landroid/view/ViewGroup$LayoutParams;)V",
            &[Object(&button), Object(&params)],
        )?;
    }
    Ok(parent)
}
