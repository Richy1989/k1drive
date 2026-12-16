use std::time::Duration;

use super::*;
use crate::drive_api::ApiRefusal;

fn answered(status: u16, reason: &str) -> ApiError {
    ApiError::Answered(Box::new(ApiRefusal { status, reason: reason.into(), message: "m".into(), retry_after: None }))
}

#[test]
fn each_answer_of_google_is_its_cloud_error() {
    assert_eq!(to_cloud_error(ApiError::SignedOut), CloudError::SignedOut);
    assert_eq!(to_cloud_error(ApiError::Transient("t".into())), CloudError::Transient("t".into()));
    for reason in ["userRateLimitExceeded", "rateLimitExceeded", "dailyLimitExceeded"] {
        assert_eq!(to_cloud_error(answered(403, reason)), CloudError::Throttled { retry_after: None }, "{reason}");
    }
    let waited = ApiError::Answered(Box::new(ApiRefusal { status: 429, reason: String::new(), message: "m".into(), retry_after: Some(Duration::from_secs(5)) }));
    assert_eq!(to_cloud_error(waited), CloudError::Throttled { retry_after: Some(Duration::from_secs(5)) });
    assert_eq!(to_cloud_error(answered(403, "storageQuotaExceeded")), CloudError::NoSpace);
    assert_eq!(to_cloud_error(answered(403, "insufficientFilePermissions")), CloudError::Forbidden);
    assert_eq!(to_cloud_error(answered(403, "accessNotConfigured")), CloudError::Failed(API_NOT_ENABLED.into()), "the person's step, said");
    assert_eq!(to_cloud_error(answered(404, "notFound")), CloudError::NotFound);
    assert_eq!(to_cloud_error(answered(400, "invalid")), CloudError::Refused("m".into()));
    assert!(matches!(to_cloud_error(answered(401, "authError")), CloudError::Transient(_)));
    assert!(matches!(to_cloud_error(answered(500, "backendError")), CloudError::Transient(_)));
    assert!(matches!(to_cloud_error(answered(409, "duplicate")), CloudError::Failed(_)));
}
