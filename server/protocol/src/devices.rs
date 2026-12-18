use super::{Deserialize, JsonSchema, Serialize};
model!(Invite { request_id: String });
model!(Invitation {
    /// Private five-minute bearer code. Do not log this or its QR.
    code: String,
    /// SVG encoding exactly the same code.
    qr_svg: String,
    /// Unix time in milliseconds.
    expires_at: u64
});
model!(Join {
    request_id: String,
    code: String
});
model!(RemoveDevice {
    request_id: String,
    device_id: String
});
model!(Device {device_id:String,address:String,last_sync:Option<u64>});
model!(Devices {device_id:String,founder_id:String,devices:Vec<Device>,revoked:Vec<String>});
