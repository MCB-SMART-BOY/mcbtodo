use jni::{
    Env,
    errors::Result,
    jni_sig as sig, jni_str as js,
    objects::{
        JObject,
        JValue::{Float, Int, Object},
    },
};

// The same density-independent geometry is used by the emulator's caption and
// button locator. The four equal-width buttons have no editable content.
pub(super) fn panel<'local>(env: &mut Env<'local>, service: &JObject) -> Result<JObject<'local>> {
    let resources = env
        .call_method(
            service,
            js!("getResources"),
            sig!("()Landroid/content/res/Resources;"),
            &[],
        )?
        .l()?;
    let metrics = env
        .call_method(
            resources,
            js!("getDisplayMetrics"),
            sig!("()Landroid/util/DisplayMetrics;"),
            &[],
        )?
        .l()?;
    let density = env.get_field(metrics, js!("density"), sig!("F"))?.f()?;
    let dp = |value: f32| Int((value * density).round() as i32);
    let context = &sig!("(Landroid/content/Context;)V");
    let parent = env.new_object(
        js!("android/widget/LinearLayout"),
        context,
        &[Object(service)],
    )?;
    env.call_method(&parent, js!("setOrientation"), sig!("(I)V"), &[Int(1)])?;
    env.call_method(
        &parent,
        js!("setBackgroundColor"),
        sig!("(I)V"),
        &[Int(0xffe8ebf5u32 as i32)],
    )?;
    // The test display's three-button navigation covers its bottom 48 dp.
    // Leave the entire button and an additional 8 dp above that inset.
    env.call_method(
        &parent,
        js!("setPadding"),
        sig!("(IIII)V"),
        &[dp(6.), dp(5.), dp(6.), dp(56.)],
    )?;

    let title = env.new_object(js!("android/widget/TextView"), context, &[Object(service)])?;
    let caption = env.new_string("仅限 mcbtodo · 安卓排程验证 · 加号附带 🙂")?;
    env.call_method(
        &title,
        js!("setText"),
        sig!("(Ljava/lang/CharSequence;)V"),
        &[Object(&caption)],
    )?;
    env.call_method(
        &title,
        js!("setTextColor"),
        sig!("(I)V"),
        &[Int(0xff24314eu32 as i32)],
    )?;
    env.call_method(&title, js!("setGravity"), sig!("(I)V"), &[Int(17)])?;
    env.call_method(&title, js!("setTextSize"), sig!("(F)V"), &[Float(13.)])?;
    let add_child = &sig!("(Landroid/view/View;II)V");
    env.call_method(
        &parent,
        js!("addView"),
        add_child,
        &[Object(&title), Int(-1), dp(30.)],
    )?;
    let row = env.new_object(
        js!("android/widget/LinearLayout"),
        context,
        &[Object(service)],
    )?;
    env.call_method(
        &parent,
        js!("addView"),
        add_child,
        &[Object(&row), Int(-1), dp(60.)],
    )?;
    for (index, key) in super::KEYS.iter().enumerate() {
        let button = env.new_object(js!("android/widget/Button"), context, &[Object(service)])?;
        let label = env.new_string(key.label)?;
        env.call_method(
            &button,
            js!("setId"),
            sig!("(I)V"),
            &[Int(index as i32 + 1)],
        )?;
        env.call_method(
            &button,
            js!("setText"),
            sig!("(Ljava/lang/CharSequence;)V"),
            &[Object(&label)],
        )?;
        env.call_method(&button, js!("setTextSize"), sig!("(F)V"), &[Float(14.)])?;
        env.call_method(&button, js!("setPadding"), sig!("(IIII)V"), &[Int(0); 4])?;
        env.call_method(
            &button,
            js!("setOnClickListener"),
            sig!("(Landroid/view/View$OnClickListener;)V"),
            &[Object(service)],
        )?;
        let params = env.new_object(
            js!("android/widget/LinearLayout$LayoutParams"),
            sig!("(IIF)V"),
            &[Int(0), Int(-1), Float(1.)],
        )?;
        env.call_method(
            &row,
            js!("addView"),
            sig!("(Landroid/view/View;Landroid/view/ViewGroup$LayoutParams;)V"),
            &[Object(&button), Object(&params)],
        )?;
    }
    Ok(parent)
}
