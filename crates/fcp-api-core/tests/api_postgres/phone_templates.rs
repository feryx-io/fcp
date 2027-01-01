//! Phone templates, route by route (docs/DEEP_TESTING.md D3b).

use super::*;

/// A tenant's phone templates: listed and read in the tenant, changed
/// with their body checked, and not deleted while a phone names one.
#[tokio::test]
async fn a_phone_template_is_changed_and_not_deleted_from_under_a_phone() {
    let app = require_app!();
    let template = app.create_template(app.tenant_a, "line=${line}\n").await;
    let theirs = app.create_template(app.tenant_b, "theirs\n").await;
    let path = format!("/api/v1/config-templates/{template}");

    let listed = app
        .admin(Method::GET, "/api/v1/config-templates", None)
        .await;
    assert_eq!(listed.status, StatusCode::OK, "{}", listed.text);
    let ids: Vec<&str> = listed
        .json
        .as_array()
        .unwrap()
        .iter()
        // The platform's starters are every tenant's (docs/PHONE_MODELS.md
        // §3.4); of the tenants', only its own.
        .filter(|t| t["platform"] == false)
        .map(|t| t["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, vec![template.as_str()], "{}", listed.text);

    let got = app.admin(Method::GET, &path, None).await;
    assert_eq!(got.status, StatusCode::OK, "{}", got.text);
    assert_eq!(got.json["vendor"], "yealink");
    assert_eq!(got.json["template_body"], "line=${line}\n");
    let not_ours = app
        .admin(
            Method::GET,
            &format!("/api/v1/config-templates/{theirs}"),
            None,
        )
        .await;
    assert_eq!(not_ours.status, StatusCode::NOT_FOUND, "{}", not_ours.text);

    // A body a phone could not be given, and a vendor there is none of,
    // are refused; the rest is kept.
    let broken = app
        .admin(
            Method::PATCH,
            &path,
            Some(json!({ "template_body": "{% if x %}never closed" })),
        )
        .await;
    assert_eq!(broken.status, StatusCode::BAD_REQUEST, "{}", broken.text);
    assert!(broken.text.contains("template_body"), "{}", broken.text);
    let no_vendor = app
        .admin(Method::PATCH, &path, Some(json!({ "vendor": "acme" })))
        .await;
    assert_eq!(
        no_vendor.status,
        StatusCode::BAD_REQUEST,
        "{}",
        no_vendor.text
    );
    let changed = app
        .admin(
            Method::PATCH,
            &path,
            Some(json!({ "name": "Yealink T5x", "model_pattern": "T5*",
                         "template_body": "{{ device_name }}\n", "vendor": "polycom" })),
        )
        .await;
    assert_eq!(changed.status, StatusCode::OK, "{}", changed.text);
    assert_eq!(changed.json["name"], "Yealink T5x");
    assert_eq!(changed.json["model_pattern"], "T5*");
    assert_eq!(changed.json["vendor"], "polycom");
    let any_model = app
        .admin(Method::PATCH, &path, Some(json!({ "model_pattern": "" })))
        .await;
    assert_eq!(
        any_model.json["model_pattern"],
        Value::Null,
        "{}",
        any_model.text
    );
    assert_eq!(any_model.json["template_body"], "{{ device_name }}\n");
    let b_patch = app
        .admin_in(
            app.tenant_b,
            Method::PATCH,
            &path,
            Some(json!({ "name": "mine" })),
        )
        .await;
    assert_eq!(b_patch.status, StatusCode::NOT_FOUND, "{}", b_patch.text);

    // A phone that names it holds it.
    let (device, _) = app
        .create_phone("Front desk", "AA:BB:CC:DD:EE:51", None)
        .await;
    let named = app
        .patch_device(&device, json!({ "config_template_id": template }))
        .await;
    assert_eq!(named.status, StatusCode::OK, "{}", named.text);
    let held = app.admin(Method::DELETE, &path, None).await;
    assert_eq!(held.status, StatusCode::CONFLICT, "{}", held.text);
    assert!(held.text.contains("Front desk"), "{}", held.text);
    let b_delete = app
        .admin_in(app.tenant_b, Method::DELETE, &path, None)
        .await;
    assert_eq!(b_delete.status, StatusCode::NOT_FOUND, "{}", b_delete.text);

    let other = app.create_template(app.tenant_a, "other\n").await;
    let moved = app
        .patch_device(&device, json!({ "config_template_id": other }))
        .await;
    assert_eq!(moved.status, StatusCode::OK, "{}", moved.text);
    let deleted = app.admin(Method::DELETE, &path, None).await;
    assert_eq!(deleted.status, StatusCode::NO_CONTENT, "{}", deleted.text);
    let after = app.admin(Method::GET, &path, None).await;
    assert_eq!(after.status, StatusCode::NOT_FOUND, "{}", after.text);
    app.finish().await;
}
