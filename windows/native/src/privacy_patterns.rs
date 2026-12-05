use super::{Kind, Mode};
use fancy_regex::{Regex, RegexBuilder};
use std::sync::LazyLock;

pub(super) fn compile(pattern: &str) -> Result<Regex, fancy_regex::Error> {
    RegexBuilder::new(pattern).backtrack_limit(100_000).build()
}
fn built(pattern: &str) -> Regex {
    compile(pattern).expect("invalid built-in privacy pattern")
}

pub(super) static EMAIL: LazyLock<Regex> = LazyLock::new(|| {
    built(
        r#"(?i)[A-Z0-9._%+\-]+\s*@\s*[A-Z0-9\-]+(?:\s*\.\s*[A-Z0-9\-]+)*\s*\.\s*[A-Z]{2,}(?![A-Z0-9\-])"#,
    )
});
pub(super) static NUMBERS: LazyLock<Regex> = LazyLock::new(|| {
    built(
        r#"(?i)(?<![A-Z0-9_.])(?:\+86[ \t\-]*)?(?:[0-9][ \t\u00a0\u2009\-‐–]?){5,}[0-9X](?![A-Z0-9_]|\.[0-9])"#,
    )
});
pub(super) static STANDALONE_MASKED_MOBILE: LazyLock<Regex> = LazyLock::new(|| {
    built(
        r#"(?i)(?<![A-Z0-9_.])(?:\+86[ \t\-]*)?1[3-9][0-9][ \t\-]?[*•●·⋅…xX]{2,6}[ \t\-]?[0-9]{4}(?![A-Z0-9_])"#,
    )
});
pub(super) static STANDALONE_MASKED_IDENTITY: LazyLock<Regex> = LazyLock::new(|| {
    built(r#"(?i)(?<![A-Z0-9_.])[1-9][0-9]{5}[ \t]?[*•●·⋅…xX]{4,12}[ \t]?[0-9X]{2,4}(?![A-Z0-9_])"#)
});
pub(super) static STANDALONE_MASKED_CARD: LazyLock<Regex> = LazyLock::new(|| {
    built(
        r#"(?i)(?<![A-Z0-9_.])(?:[0-9]{4}[ \t\-]?[*•●·⋅…]{3,5}[ \t\-]?[*•●·⋅…]{3,5}[ \t\-]?[0-9]{4}|[0-9]{6}[ \t\-]?[*•●·⋅…]{4,10}[ \t\-]?[0-9]{4})(?![A-Z0-9_])"#,
    )
});
pub(super) static LANDLINE: LazyLock<Regex> = LazyLock::new(|| {
    built(
        r#"(?i)(?<![A-Z0-9_.])(?:\+86[ \t\-]*)?(?:\(0[1-9][0-9]{1,2}\)|0[1-9][0-9]{1,2})[ \t\-]*[2-9][0-9]{6,7}(?:[ \t]*(?:转|分机|ext\.?)[ \t]*[0-9]{1,6})?(?![A-Z0-9_]|\.[0-9])"#,
    )
});
pub(super) static IP: LazyLock<Regex> = LazyLock::new(|| {
    built(
        r#"(?i)(?<![A-Z0-9_.])(?:[0-9]{1,3}[ \t]*[.,·][ \t]*){3}[0-9]{1,3}(?:[ \t]*:[ \t]*[0-9]{1,5}|/[0-9]{1,2})?(?![A-Z0-9_.])"#,
    )
});
pub(super) static IPV6: LazyLock<Regex> = LazyLock::new(|| {
    built(
        r#"(?i)(?<![0-9A-F:])(?:\[(?:[0-9A-F]{0,4}:){2,}[0-9A-F:.]*\](?::[0-9]{1,5})?|(?:[0-9A-F]{0,4}:){2,}[0-9A-F:.]*)(?![0-9A-F:])"#,
    )
});
pub(super) static HOST: LazyLock<Regex> = LazyLock::new(|| {
    built(
        r#"(?i)(?<![A-Z0-9_\-])(?:[A-Z0-9](?:[A-Z0-9\-]*[A-Z0-9])?\.)+[A-Z][A-Z0-9\-]*(?::[0-9]{1,5})?(?![A-Z0-9_\-])"#,
    )
});
pub(super) static TOKEN: LazyLock<Regex> = LazyLock::new(|| {
    built(
        r#"(?i)(?<![A-Z0-9_-])(?:eyJ[A-Z0-9_-]{5,}\.[A-Z0-9_-]{6,}\.[A-Z0-9_-]+|(?:sk-|gh[pousr]_|github_pat_|xox[baprs]-|glpat-|LTAI|AKIA|ASIA|AKID|(?:sk|pk|rk)_(?:live|test)_|whsec_)[A-Z0-9_-]{1,32}[ \t]*(?:[*•●·⋅…][*•●·⋅….\- \t]*|\.{3,}[ \t]*)[A-Z0-9]{3,16}|gh[pousr]_[A-Z0-9]{20,}|github_pat_[A-Z0-9_]{20,}|sk-[A-Z0-9_-]{20,}|xox[baprs]-[A-Z0-9-]{10,})(?![A-Z0-9_-])"#,
    )
});
pub(super) static CLOUD_TOKEN: LazyLock<Regex> = LazyLock::new(|| {
    built(
        r#"(?<![A-Za-z0-9_-])(?:AKIA[0-9A-Z]{16}|ASIA[0-9A-Z]{16}|LTAI[A-Za-z0-9]{12,24}|AKID[A-Za-z0-9]{20,}|AIza[0-9A-Za-z_-]{30,}|glpat-[A-Za-z0-9_-]{16,}|hf_[A-Za-z0-9]{20,}|npm_[A-Za-z0-9]{20,}|pypi-[A-Za-z0-9_-]{20,}|(?:sk|pk|rk)_(?:live|test)_[A-Za-z0-9]{16,}|whsec_[A-Za-z0-9]{16,})(?![A-Za-z0-9_-])"#,
    )
});
pub(super) static WEBHOOK_TOKEN: LazyLock<Regex> = LazyLock::new(|| {
    built(
        r#"(?i)(?:open\.(?:feishu\.cn|larksuite\.com)/open-apis/bot/v2/hook/([A-Z0-9\-]{16,})|qyapi\.weixin\.qq\.com/cgi-bin/webhook/send\?key=([A-Z0-9\-]{16,})|hooks\.slack\.com/services/([A-Z0-9/]{20,}))"#,
    )
});
pub(super) static UNLABELLED_TOKEN: LazyLock<Regex> =
    LazyLock::new(|| built(r#"(?i)(?<![A-Z0-9_])[A-Z0-9_-]{24,128}(?![A-Z0-9_-])"#));
pub(super) static CONTINUATION_TOKEN: LazyLock<Regex> =
    LazyLock::new(|| built(r#"(?i)^[A-Z0-9_+./=\-]{10,}$"#));
pub(super) static CONTINUATION_LABEL: LazyLock<Regex> =
    LazyLock::new(|| built(r#"(?i)^(?:[A-Z][A-Z0-9_-]{0,22}|[\p{Han}]{2,8})\s*[:=]"#));
pub(super) static BEARER: LazyLock<Regex> = LazyLock::new(|| {
    built(r#"(?i)\b(?:Bearer|Basic)[ \t]+(?<value>[A-Z0-9_.+/=\-]{8,})(?![A-Z0-9_])"#)
});
pub(super) static CREDENTIAL_URI: LazyLock<Regex> = LazyLock::new(|| {
    built(
        r#"(?i)\b(?:https?|postgres(?:ql)?|mysql|mongodb(?:\+srv)?|redis|amqp)://(?<value>[^/\s@]+:[^/\s@]+)@"#,
    )
});
pub(super) static QUERY_SECRET: LazyLock<Regex> = LazyLock::new(|| {
    built(
        r#"(?i)[?&](?<key>access_token|refresh_token|id_token|auth_token|token|api[_-]?key|client[_-]?secret|password|passwd|pwd|signature|code|otp)=(?<value>[^&#\s]+)"#,
    )
});
pub(super) static KEY_BLOCK: LazyLock<Regex> = LazyLock::new(|| {
    built(r#"(?i)-----\s*(BEGIN|END)\s+(?:[A-Z0-9]+[ \t]+)*PRIVATE[ \t]+KEY\s*-----"#)
});
pub(super) static ORDER: LazyLock<Regex> = LazyLock::new(|| {
    built(
        r#"(?i)订单(?:号|编号)|流水(?:号|编号)|运单号|快递单号|单据号|跟踪号|order[ _-]?(?:id|number|no\.?)|tracking[ _-]?(?:id|number)"#,
    )
});

pub(super) struct Field {
    pub kind: Kind,
    pub header: Regex,
    pub label: Regex,
    pub value: Regex,
}
pub(super) static FIELDS: LazyLock<Vec<Field>> = LazyLock::new(|| {
    [
    (Kind::Credentials, r#"账号\s*/?\s*密码|账户\s*/?\s*密码|登录账号|登录名|账户名|用户名|账号|帐号|账户|口令|密码|user[ _-]?name|login[ _-]?id|account|pass(?:word|wd)|pwd"#, r#"[^\s，,；;。|｜"']+"#),
    (Kind::VerificationCode, r#"短信验证码|动态验证码|验证码|动态口令|one[ _-]time[ _-]code|verification[ _-]code|otp"#, r#"[0-9OIlS]{4,8}(?![A-Z0-9])"#),
    (Kind::Token, r#"访问令牌|刷新令牌|访问密钥|签名密钥|私钥|密钥|authorization|proxy-authorization|access[_ -]?token|refresh[_ -]?token|id[_ -]?token|auth[_ -]?token|token|x-api-key|api[_ -]?key|client[_ -]?secret|secret[_ -]?key|access[_ -]?key|secret"#, r#"[^\s，,；;。|｜<>{}\[\]"']+"#),
    (Kind::Cookie, r#"set-cookie|cookie"#, r#"[^\r\n|｜]+"#),
    (Kind::Name, r#"持卡人姓名|收件人姓名|联系人姓名|客户姓名|收货人|收件人|寄件人|联系人|申请人|姓名|full[ _-]?name|recipient|name"#, r#"[A-Za-z][A-Za-z'’-]*(?:[ \t]+[A-Za-z][A-Za-z'’-]*){0,3}|[\p{Han}·]{2,12}"#),
    (Kind::EmployeeId, r#"员工编号|员工号|工号|employee[_ -]?(?:id|number|no\.?)"#, r#"[^\s，,；;。|｜<>{}\[\]"']+"#),
    (Kind::Address, r#"收货地址|收件地址|寄件地址|详细地址|家庭住址|联系地址|住址|地址|shipping[ _-]?address|mailing[ _-]?address|address"#, r#"[^\r\n|｜]+"#),
    (Kind::Mobile, r#"手机号(?:码)?|手机|移动电话|mobile(?:[ _-]?number)?|cell(?:[ _-]?phone)?"#, r#"(?:\+86[ \t-]*)?[0-9OIilSXx*•●][0-9OIilSXx*•● \t\-‐–]{6,20}[0-9OIilSXx*•●]"#),
    (Kind::Landline, r#"固定电话|座机(?:号码)?|办公电话|联系电话|联系方式|联系号码|电话(?:号码)?|telephone|phone(?:[ _-]?number)?"#, r#"[0-9OIilSXx*•●][0-9OIilSXx*•● \t\-‐–]{5,18}[0-9OIilSXx*•●]"#),
    (Kind::Identity, r#"公民身份号码|公民身份号|身份证(?:号(?:码)?)?|证件号码|证件号|identity[ _-]?(?:number|no\.?)|id[ _-]?(?:number|no\.?)"#, r#"[0-9OIilSXx*•●][0-9OIilSXx*•● \t\-‐–]{12,34}[0-9OIilSXx*•●]"#),
    (Kind::BankCard, r#"银行卡(?:号(?:码)?)?|信用卡(?:号(?:码)?)?|借记卡(?:号(?:码)?)?|卡号|card[ _-]?(?:number|no\.?)|pan"#, r#"[0-9OIilSXx*•●][0-9OIilSXx*•● \t\-‐–]{9,35}[0-9OIilSXx*•●]"#),
 ].into_iter().map(|(kind, label, value)| Field {kind,
header: built(&format!("(?i)^(?:{label})\\s*[:=]?\\s*$")),
label: built(&format!(r#"(?i)(?<![A-Z0-9_?&./-])(?:{label})["']?\s*[:=]\s*"#)),
value: built(&format!("(?i)^(?:{value})"))
}).collect()
});

pub const RULES: &[(Kind, &str, Mode)] = &[
    (Kind::Mobile, "大陆手机号", Mode::Automatic),
    (Kind::Landline, "座机号码", Mode::Automatic),
    (Kind::Identity, "身份证号", Mode::Automatic),
    (Kind::BankCard, "银行卡号", Mode::Automatic),
    (Kind::Email, "邮箱", Mode::Automatic),
    (Kind::Name, "姓名", Mode::Review),
    (Kind::EmployeeId, "工号", Mode::Review),
    (Kind::Address, "详细地址", Mode::Review),
    (Kind::Credentials, "账号和密码", Mode::Automatic),
    (Kind::VerificationCode, "验证码", Mode::Automatic),
    (Kind::Token, "Token、API Key 和密钥", Mode::Automatic),
    (Kind::Cookie, "Cookie", Mode::Automatic),
    (Kind::PrivateIp, "内网 IP 和端口", Mode::Automatic),
    (Kind::InternalDomain, "内部域名", Mode::Automatic),
    (Kind::Barcode, "二维码和条形码", Mode::Off),
    (Kind::Face, "人脸", Mode::Off),
];
pub(super) static ORDER_LABEL: LazyLock<Regex> = LazyLock::new(|| {
    built(&format!(
        r#"(?i)(?:{})['"]?\s*[:=]\s*"#,
        ORDER.as_str().trim_start_matches("(?i)")
    ))
});
pub(super) const CHINESE_PLACEHOLDERS: &[&str] = &[
    "管理",
    "设置",
    "配置",
    "重置",
    "修改",
    "更改",
    "更换",
    "忘记",
    "忘记密码",
    "找回密码",
    "安全",
    "安全中心",
    "中心",
    "权限",
    "未设置",
    "未填写",
    "未绑定",
    "未验证",
    "已启用",
    "已开启",
    "已关闭",
    "已绑定",
    "已验证",
    "暂无",
    "无",
    "必填",
    "选填",
    "可选",
    "默认",
    "发送",
    "获取",
    "发送验证码",
    "获取验证码",
    "重新发送",
    "点击",
    "查看",
    "复制",
    "隐藏",
    "显示",
    "生成",
    "创建",
    "新建",
    "删除",
    "编辑",
    "保存",
    "取消",
    "确认",
    "提交",
    "登录",
    "注册",
    "输入",
    "请输入",
    "填写",
    "请填写",
];
pub(super) const CHINESE_PLACEHOLDER_PREFIXES: &[&str] = &[
    "请输入",
    "请填写",
    "请选择",
    "忘记密码",
    "找回密码",
    "发送验证码",
    "获取验证码",
    "点击",
];
pub(super) const ENGLISH_PLACEHOLDERS: &[&str] = &[
    "required",
    "optional",
    "none",
    "null",
    "nil",
    "undefined",
    "n/a",
    "empty",
    "unknown",
    "default",
    "placeholder",
    "settings",
    "setting",
    "management",
    "manage",
    "security",
    "forgot",
    "reset",
    "change",
    "edit",
    "update",
    "create",
    "generate",
    "delete",
    "remove",
    "copy",
    "show",
    "hide",
    "view",
    "enable",
    "enabled",
    "disable",
    "disabled",
    "enter",
    "input",
    "type",
    "select",
    "choose",
    "login",
    "signin",
    "signup",
    "submit",
    "cancel",
    "save",
    "confirm",
];
pub(super) const ENGLISH_PLACEHOLDER_PREFIXES: &[&str] =
    &["enter ", "input ", "please ", "forgot ", "your "];
