using System.Drawing;
using TapSnap.Windows;

static RecognizedLine Line(string text, int x = 20, int y = 10) =>
    RecognizedLine.From([new RecognizedWord(text, new RectangleF(x, y, text.Length * 8, 16))])!;

static void Require(bool condition, string name)
{
    if (!condition) throw new InvalidOperationException(name);
    Console.WriteLine($"通过 {name}");
}

static RecognizedLine OcrLine(string text, int x, int y, int width, int height = 16) =>
    new(text, new RectangleF(x, y, width, height), [new RecognizedWord(text, new RectangleF(x, y, width, height))]);

var paragraphs = OcrTextDocument.From([
    OcrLine("识别结果可以按段整理", 10, 10, 184),
    OcrLine("也保留原图行。", 10, 30, 96),
    OcrLine("Another paragraph starts here", 10, 63, 187),
    OcrLine("and is joined with a space.", 10, 83, 173)
]);
Require(paragraphs.Paragraphs.Length == 2 && paragraphs.LineRows.Length == 4 &&
    paragraphs.Paragraphs[0].Text == "识别结果可以按段整理也保留原图行。" &&
    paragraphs.Paragraphs[0].Bounds == new RectangleF(10, 10, 184, 36) &&
    paragraphs.Paragraphs[1].Text == "Another paragraph starts here and is joined with a space." &&
    paragraphs.CopyText(true).Split(Environment.NewLine).Length == 4, "OCR 可按版面合并中英文段落并保留原图行和定位框");

foreach (var texts in new[]
{
    new[] { "if ready:", "    send(message)", "    save(message)" },
    new[] { "for item in items:", "if item is None:", "continue" },
    new[] { "    let count = 2", "\tprint(count)", "notify()" },
    new[] { "2026-12-17 10:15:21 INFO ready", "2026-12-17 10:15:22 WARN retry", "10:15:23 INFO done" },
    new[] { "https://example.com/api/username", "Details?group=abc&id=123" },
    new[] { "docs.example.org/guide/setup", "notes?user=li", "ops@example.org" },
    new[] { "/Users/test/My Files", @"D:\Work\report.txt", "../src/main.swift" },
    new[] { "001245", "09.50", "192.0.2.1:8080" }
})
{
    var structured = OcrTextDocument.From(texts.Select((value, index) => OcrLine(value, 10, index * 20, 220)).ToArray());
    Require(structured.CopyText(false) == string.Join(Environment.NewLine, texts) &&
        structured.CopyText(true) == structured.CopyText(false), $"OCR 保留结构化行原文、空格和换行 {texts[0]}");
}
var fieldRows = new[] { "处理完成", "批次 CM-7381-R", "同步时间 17:52" };
var queryRows = new[] { "SELECT name, score", "FROM audit_log", "WHERE score > 0" };
foreach (var rows in new[] { fieldRows, queryRows })
{
    var fields = OcrTextDocument.From(rows.Select((t, i) => OcrLine(t, 10, i * 22, t.Length * 10)).ToArray());
    Require(fields.CopyText(false) == string.Join(Environment.NewLine, rows), $"按段复制时保留字段行 {rows[0]}");
}
var snippet = new[] { "def write(data):", "if data:", "save(data)", "    return data" };
var codeOffsets = new[] { 0, 39, 81, 40 };
var codeCopy = OcrTextDocument.From(snippet.Select((t, i) => OcrLine(t, 10 + codeOffsets[i], i * 24, t.Length * 10)).ToArray());
Require(codeCopy.CopyText(false) == string.Join(Environment.NewLine, snippet[0], "    if data:", "        save(data)", snippet[3]) &&
    codeCopy.CopyText(true) == string.Join(Environment.NewLine, snippet), "仅按段复制时根据代码位置还原缩进，保留已有空格");
var clockWrap = OcrTextDocument.From([OcrLine("We met at 10:45 to discuss", 10, 0, 210),
    OcrLine("the latest report.", 10, 20, 140)]);
Require(clockWrap.CopyText(false) == "We met at 10:45 to discuss the latest report.", "带时间的普通段落可自然换行");

var addressWrap = OcrTextDocument.From([OcrLine("The gateway responds from", 10, 0, 180),
    OcrLine("192.0.2.26 during deployment.", 10, 20, 190)]);
Require(addressWrap.CopyText(false) == "The gateway responds from 192.0.2.26 during deployment.",
    "OCR 以 IP 开头的续行仍按正文连接");

var menuLabels = OcrTextDocument.From([OcrLine("打开最近项目", 10, 10, 84),
    OcrLine("保存", 11, 39, 33), OcrLine("另存为", 10, 70, 49)]);
Require(menuLabels.Paragraphs.Length == 3 && menuLabels.CopyText(false) == menuLabels.CopyText(true),
    "单列短菜单标签按原图行复制");
var shortProse = OcrTextDocument.From([OcrLine("天气转凉", 10, 10, 65),
    OcrLine("出门请记得", 10, 35, 80), OcrLine("带外套。", 10, 60, 65)]);
var denseProse = OcrTextDocument.From([OcrLine("一段短文", 10, 10, 65),
    OcrLine("刚好分成", 10, 28, 65), OcrLine("三行", 10, 46, 33)]);
Require(shortProse.CopyText(false) == "天气转凉出门请记得带外套。" &&
    denseProse.CopyText(false) == "一段短文刚好分成三行", "有标点或紧密换行的中文正文仍按段连接");

var columns = OcrTextDocument.From([
    OcrLine("Across two columns", 10, 0, 415, 24),
    OcrLine("Right column sentence", 230, 41, 142),
    OcrLine("Left column sentence", 10, 40, 148),
    OcrLine("continued on the left.", 10, 60, 143),
    OcrLine("continued on the right.", 230, 61, 154)
]);
Require(columns.Paragraphs.Select(row => row.Text).SequenceEqual(new[] {
    "Across two columns", "Left column sentence continued on the left.", "Right column sentence continued on the right."
}) && columns.LineRows[1].Text.StartsWith("Left"), "OCR 段落先读完左栏，原图行沿横向位置排序");

var ruled = OcrTextDocument.From([
    OcrLine("# 数据摘要", 8, 0, 120, 20), OcrLine("名称", 8, 40, 60),
    OcrLine("数量", 118, 40, 60), OcrLine("样例", 8, 72, 60), OcrLine("3", 118, 72, 20)
]);
var ruledGrid = new TableGrid([30, 64, 100], [0, 100, 200]);
Require(OcrMarkdown.Source(ruled, () => OcrTable.Read(ruledGrid, ruled.OriginalLines)) ==
    "# 数据摘要\n\n| 名称 | 数量 |\n| --- | --- |\n| 样例 | 3 |", "Markdown 同时保留可见标题与表格网格");
var literal = OcrTextDocument.From([OcrLine("| 名称 | 值 |", 10, 10, 130),
    OcrLine("| --- | --- |", 10, 30, 130), OcrLine("| A | B |", 10, 50, 130)]);
Require(OcrMarkdown.Source(literal, () => throw new InvalidOperationException()) ==
    "| 名称 | 值 |\n| --- | --- |\n| A | B |", "截图已有 Markdown 表格时保留原语法");

var splitCells = OcrTextDocument.From([
    new RecognizedLine("商品名称  单价", new RectangleF(8, 40, 140, 16), [
        new("商品", new RectangleF(8, 40, 32, 16)), new("名称", new RectangleF(40, 40, 32, 16)),
        new("单", new RectangleF(116, 40, 16, 16)), new("价", new RectangleF(132, 40, 16, 16))]),
    new RecognizedLine("A  B|C", new RectangleF(8, 72, 70, 16), [
        new("A", new RectangleF(8, 72, 8, 16)), new("B|C", new RectangleF(35, 72, 24, 16))]),
    new RecognizedLine("12.50", new RectangleF(120, 72, 40, 16), [
        new("12", new RectangleF(120, 72, 16, 16)), new("50", new RectangleF(144, 72, 16, 16))])
]);
var splitTable = OcrTable.Read(ruledGrid, splitCells.OriginalLines);
Require(splitTable.Cells[1][0] == "A  B|C" && OcrMarkdown.Source(splitCells, () => splitTable) ==
    "| 商品名称 | 单价 |\n| --- | --- |\n| A  B\\|C | 12.50 |", "Markdown 按网格拆分跨列文字，保留同格原有中文、空格、竖线和小数点");
var refund = new RecognizedLine("退款  -12.50", new RectangleF(8, 72, 158, 16), [
    new("退款", new RectangleF(8, 72, 32, 16)), new("12", new RectangleF(120, 72, 16, 16)),
    new("50", new RectangleF(144, 72, 16, 16))]);
Require(OcrTable.Read(ruledGrid, [refund]).Cells[1].SequenceEqual(new[] { "退款", "-12.50" }) &&
    OcrTable.Read(ruledGrid, [refund with { Text = "退款  -12.49" }]).HasPartialLine,
    "跨列分割保留没有独立词框的负号，词框与原文不一致时不强制转换表格");

var borderless = OcrTextDocument.From([
    OcrLine("项目进度", 25, 15, 90),
    OcrLine("项目", 25, 52, 38), OcrLine("状态", 205, 52, 38), OcrLine("备注", 400, 52, 38),
    OcrLine("可用", 400, 81, 38), OcrLine("TapSnap", 25, 81, 64),
    OcrLine("录屏", 26, 109, 38), OcrLine("完成", 204, 110, 38), OcrLine("已验证", 401, 109, 50),
    OcrLine("截图", 25, 138, 38), OcrLine("处理中", 206, 138, 50),
    OcrLine("以上为示例。", 25, 178, 100)
]);
Require(OcrMarkdown.Source(borderless) == "项目进度\n\n| 项目 | 状态 | 备注 |\n| --- | --- | --- |\n" +
    "| TapSnap |  | 可用 |\n| 录屏 | 完成 | 已验证 |\n| 截图 | 处理中 |  |\n\n以上为示例。",
    "Markdown 无框表按列对齐，空格不挤占后列且保留上下文");

var totals = new[] {
    OcrLine("Month", 30, 20, 47), OcrLine("Total", 290, 20, 40),
    OcrLine("February", 30, 48, 65), OcrLine("12,000", 280, 48, 50),
    OcrLine("March", 30, 76, 50), OcrLine("458", 304, 76, 26)
};
var totalsMarkdown = "| Month | Total |\n| --- | --- |\n| February | 12,000 |\n| March | 458 |";
Require(OcrMarkdown.Source(OcrTextDocument.From(totals)) == totalsMarkdown, "Markdown 无框表恢复右对齐的数值列");
var withGap = OcrTextDocument.From([.. totals, OcrLine("April", 30, 104, 40),
    OcrLine("May", 30, 132, 35), OcrLine("17", 314, 132, 16)]);
Require(OcrMarkdown.Source(withGap) == totalsMarkdown + "\n| April |  |\n| May | 17 |",
    "Markdown 两列表中途缺少金额时保留该行和后续行");
var twoTables = OcrTextDocument.From([.. totals, OcrLine("下一组", 30, 104, 60),
    .. totals.Select(cell => OcrLine(cell.Text, (int)cell.Bounds.X, (int)cell.Bounds.Y + 112, (int)cell.Bounds.Width))]);
Require(OcrMarkdown.Source(twoTables) == totalsMarkdown + "\n\n下一组\n\n" + totalsMarkdown,
    "Markdown 分别输出两张表和中间说明");

var sparse = OcrTextDocument.From([
    OcrLine("项目", 20, 20, 32), OcrLine("日均", 160, 20, 32), OcrLine("总量", 300, 20, 32),
    OcrLine("出库", 20, 50, 32), OcrLine("123", 300, 50, 30),
    OcrLine("入库", 20, 80, 32), OcrLine("45", 300, 80, 20),
    OcrLine("退回", 20, 110, 32), OcrLine("3", 292, 110, 8)
]);
Require(OcrMarkdown.Source(sparse).EndsWith("| 出库 |  | 123 |\n| 入库 |  | 45 |\n| 退回 |  | 3 |"),
    "Markdown 保留整列空值，靠近相邻列边缘的单字数字不左移");
var missingRule = new TableGrid([10, 39, 97], [0, 160, 350]);
Require(OcrMarkdown.Source(OcrTextDocument.From(totals), () => OcrTable.Read(missingRule, totals)) == totalsMarkdown,
    "Markdown 水平线缺失时不把对齐的两行金额拼进同一行");
var cashbook = OcrTextDocument.From([
    OcrLine("交易", 20, 20, 32), OcrLine("收入", 160, 20, 32), OcrLine("支出", 300, 20, 32),
    OcrLine("收款", 20, 50, 32), OcrLine("16240.00", 200, 50, 80),
    OcrLine("采购", 20, 80, 32), OcrLine("315.20", 360, 80, 60),
    OcrLine("退款", 20, 110, 32), OcrLine("45.90", 230, 110, 50)
]);
Require(OcrMarkdown.Source(cashbook).EndsWith("| 收款 | 16240.00 |  |\n| 采购 |  | 315.20 |\n| 退款 | 45.90 |  |"),
    "Markdown 左对齐表头与右对齐金额混排，收入支出交替留空");
var missingColumn = new TableGrid([10, 40, 70, 100, 130], [0, 130, 450]);
Require(OcrMarkdown.Source(cashbook, () => OcrTable.Read(missingColumn, cashbook.OriginalLines)) == OcrMarkdown.Source(cashbook),
    "Markdown 竖线缺失时按照文字位置保留收入和支出两列");

var pairs = OcrTextDocument.From([
    OcrLine("姓名", 30, 20, 35), OcrLine("李明", 250, 20, 35),
    OcrLine("部门", 30, 48, 35), OcrLine("研发组", 250, 48, 51),
    OcrLine("办公地", 30, 76, 51), OcrLine("三号楼", 250, 76, 51)]);
var disconnected = OcrTextDocument.From(new[] { 20, 46, 135 }.SelectMany(y => new[] {
    OcrLine("项目", 25, y, 38), OcrLine("状态", 205, y, 38), OcrLine("备注", 400, y, 38) }).ToArray());
var metricCards = OcrTextDocument.From(new[] { 20, 200, 380 }.SelectMany(x => new[] {
    OcrLine("本月访问", x, 20, 64), OcrLine("3,200", x, 50, 90, 30), OcrLine("环比增长 10%", x, 88, 90) }).ToArray());
var fenced = OcrTextDocument.From([OcrLine("~~~", 10, 0, 24), .. totals, OcrLine("~~~", 10, 104, 24)]);
Require(new[] { pairs, columns, disconnected, codeCopy, metricCards, fenced }.All(doc => !OcrMarkdown.Source(doc).Contains("| ---")),
    "Markdown 不把键值对、双栏段落、间隔过大的行、统计卡片或代码误排成表格");

var settings = new RecognitionSettings();
var positioned = PrivacyRules.Match([Line("邮箱: demo@example.com")], settings).Single();
Require(positioned.Bounds == new RectangleF(52, 10, 128, 16) && positioned.ApplyAutomatically, "只定位邮箱值的原图坐标");

var line = RecognizedLine.From([
    new RecognizedWord("138", new RectangleF(40, 30, 24, 16)),
    new RecognizedWord("0000", new RectangleF(69, 30, 32, 16)),
    new RecognizedWord("0000", new RectangleF(110, 31, 32, 16))])!;
var phone = PrivacyRules.Match([line], settings).Single();
Require(phone.Label == "大陆手机号" && phone.Bounds == new RectangleF(40, 30, 102, 17), "合并跨 OCR 词的手机号定位框");

var identities = PrivacyRules.Match([Line("身份证号: 11010519491231002X"), Line("身份证号: 110105194912310021", y: 40)], settings);
Require(identities.Count == 2 && identities[0].ApplyAutomatically && !identities[1].ApplyAutomatically, "身份证校验位决定自动打码或复核");
var invalidBirthday = PrivacyRules.Match([Line("身份证号: 110105194902310021")], settings).Single();
Require(!invalidBirthday.ApplyAutomatically, "拒绝不存在的出生日期");

var cards = PrivacyRules.Match([Line("银行卡号"), Line("4111 1111 1111 1111", y: 35),
    Line("订单号: 4111 1111 1111 1111", y: 460)], settings);
Require(cards.Count == 2 && cards[0].ApplyAutomatically && !cards[1].ApplyAutomatically, "结合列标题校验银行卡号，并保留订单号复核");

settings.Modes[PrivacyRuleKind.Email] = PrivacyRuleMode.Off;
settings.Modes[PrivacyRuleKind.Mobile] = PrivacyRuleMode.Review;
settings.InternalDomains = "corp.example, team.example";
settings.CustomRules.Add(new CustomPrivacyRule("订单引用", @"REF-[0-9]{5}", PrivacyRuleMode.Automatic));
var modified = PrivacyRules.Match([Line("demo@example.com", y: 5), Line("138 0000 0000", y: 30),
    Line("REF-00001", y: 80), Line("dev.corp.example", y: 140), Line("10.34.56.78:8080", y: 160),
    Line("203.0.113.1:80", y: 180)], settings);
Require(modified.Count == 4 && !modified[0].ApplyAutomatically && modified[1].Label == "订单引用" &&
    modified[1].ApplyAutomatically && modified[2].Label == "内部域名" && modified[3].Label == "内网 IP 和端口",
    "支持关闭、仅提示和自动遮盖，以及自定义规则与域名");

var unicode = PrivacyRules.Match([Line("手机号：１３８００００００００")], new RecognitionSettings()).Single();
Require(unicode.Bounds.X == 52 && unicode.ApplyAutomatically, "全角文字归一化保留字符位置");

var splitLabel = RecognizedLine.From([
    new RecognizedWord("身份", new RectangleF(10, 80, 30, 16)),
    new RecognizedWord("证号", new RectangleF(42, 80, 32, 16)),
    new RecognizedWord("：", new RectangleF(75, 80, 8, 16)),
    new RecognizedWord("110105194912310021", new RectangleF(90, 80, 144, 16))])!;
var splitIdentity = PrivacyRules.Match([splitLabel], new RecognitionSettings()).Single();
Require(splitIdentity.Bounds == new RectangleF(90, 80, 144, 16) && !splitIdentity.ApplyAutomatically,
    "识别拆词的中文标签并只定位低可信值");

var credentials = PrivacyRules.Match([Line("password: \"demo with spaces\""), Line("https://example.test/?password=mock-value", y: 40)],
    new RecognitionSettings());
Require(credentials.Count == 2 && credentials[0].Bounds.X == 108 && credentials[0].Bounds.Width == 128 &&
    credentials[1].Label == "账号和密码", "带引号的值和 URL 参数只定位密码");

var wrapped = PrivacyRules.Match([Line("api_key: sample-private-fragment"), Line("sample-continued-fragment0", y: 32),
    Line("another-unlabelled-value123", x: 260, y: 49)], new RecognitionSettings());
Require(wrapped.Count == 3 && wrapped[0].ApplyAutomatically && wrapped[1].ApplyAutomatically &&
    wrapped[1].Bounds.Y == 32 && !wrapped[2].ApplyAutomatically, "标记换行密钥，分离其他列的低可信候选");

var x = new RecognitionSettings();
x.CustomRules.Add(new CustomPrivacyRule("超时规则", "(a+)+$", PrivacyRuleMode.Automatic));
try
{
    PrivacyRules.Match([Line(new string('a', 5000) + "!")], x);
    throw new InvalidOperationException("有界正则执行：预期超时");
}
catch (System.Text.RegularExpressions.RegexMatchTimeoutException)
{
    Console.WriteLine("通过 在有界时间内中止自定义正则");
}

const string sampleTsv = "level\tpage_num\tblock_num\tpar_num\tline_num\tword_num\tleft\ttop\twidth\theight\tconf\ttext\n" +
    "4\t1\t1\t1\t1\t0\t5\t20\t150\t28\t-1\t\n" +
    "5\t1\t1\t1\t1\t1\t5\t20\t30\t20\t97.3\t姓名\n" +
    "5\t1\t1\t1\t1\t2\t40\t28\t65\t20\t98.2\tTest\n" +
    "5\t1\t2\t1\t1\t1\t5\t80\t60\t20\t98.2\tNext\n";
var outputLines = TesseractCli.Parse(sampleTsv, 200, 400);
Require(outputLines.Length == 2 && outputLines[0].Count == 2 && outputLines[0][0].Text == "姓名" &&
    outputLines[0][1].Bounds == new RectangleF(240, 428, 65, 20) && outputLines[1][0].Text == "Next",
    "命令行 OCR 按文本块分行并保留原图坐标");

var outboundSettings = new RecognitionSettings();
outboundSettings.Modes[PrivacyRuleKind.Email] = PrivacyRuleMode.Off;
outboundSettings.CustomRules.Add(new CustomPrivacyRule("示例序列", @"REF-[A-Z]{4}", PrivacyRuleMode.Off));
var outbound = AiTextProtection.Protect([
    Line("邮箱: demo@example.test / REF-DEMO / １２３.４５６７"),
    Line("Owner Iris Chen; note sample", y: 90),
    Line("Iris / Iris", y: 120),
    Line(new string('q', 1601), y: 160)
], outboundSettings);
var redacted = outbound.Lines[0];
Require(!redacted.Text.Contains("demo@example.test") && !redacted.Text.Contains("REF-DEMO") &&
        !redacted.Text.Contains("123.4567") && outbound.Matches.Count == 4 && outbound.Lines.Count == 3 &&
        outboundSettings.Mode(PrivacyRuleKind.Email) == PrivacyRuleMode.Off,
    "远程传输独立过滤已关闭的内置、自定义规则与长数字，屏蔽超长行");
Require(AiTextProtection.VerifyValue(outbound.Lines[1], "Iris Chen") == new RectangleF(68, 90, 72, 16) &&
    AiTextProtection.VerifyValue(outbound.Lines[1], "Iri").IsEmpty &&
    AiTextProtection.VerifyValue(outbound.Lines[2], "Iris").IsEmpty &&
    AiTextProtection.VerifyValue(redacted, "demo@example.test").IsEmpty,
    "AI 只接受可唯一定位的原文值，拒绝歧义、不完整或已遮盖的结果");

var formattedSource = Line("示例 ABC•●• 123");
var formatted = new AiTextProtection.Line(0, formattedSource, formattedSource.Text);
Require(AiTextProtection.VerifyValue(formatted, "ABC***123", PrivacyRuleKind.Token) == new RectangleF(44, 10, 80, 16) &&
    AiTextProtection.VerifyValue(formatted, "ABC***123", PrivacyRuleKind.Name).IsEmpty,
    "仅为可格式化的规则校验等价的 OCR 空格与遮罩字符");

static byte[] GridPixels(byte background, byte ink)
{
    const int width = 120, height = 90;
    var pixels = Enumerable.Repeat(background, width * height).ToArray();
    foreach (int y in new[] { 5, 45, 84 })
        for (int x = 8; x <= 112; x++) pixels[y * width + x] = ink;
    foreach (int x in new[] { 8, 60, 112 })
        for (int y = 5; y <= 84; y++) pixels[y * width + x] = ink;
    return pixels;
}
Require(new[] { TableGrid.Detect(GridPixels(255, 0), 120, 90), TableGrid.Detect(GridPixels(0, 255), 120, 90) }
    .All(grid => grid is { RowCount: 2, ColumnCount: 2 } && grid.Column(59) == 0 && grid.Column(60) == 1 &&
        grid.Row(45) == 1 && grid.Row(84) == -1) &&
    TableGrid.Detect(GridPixels(255, 255), 120, 90) is null,
    "表格识别按网格定位深浅两种主题的单元格，拒绝没有线框的图片");
var faintGrid = GridPixels(245, 234);
var thick = GridPixels(255, 0);
var solid = GridPixels(255, 255);
for (int y = 15; y < 25; y++) Array.Fill(faintGrid, (byte)0, y * 120 + 20, 8);
for (int y = 15; y < 75; y++) Array.Fill(solid, (byte)0, y * 120 + 20, 80);
foreach (int y in new[] { 5, 45, 84 })
    for (int i = 1; i < 5; i++) Array.Fill(thick, (byte)0, (y + i) * 120 + 8, 105);
Require(new[] { faintGrid, thick }.All(pixels => TableGrid.Detect(pixels, 120, 90) is { RowCount: 2, ColumnCount: 2 }) &&
    TableGrid.Detect(solid, 120, 90) is null, "深色文字不遮蔽浅灰网格，粗线不重复计行，纯色块不产生网格");

Require(TranslationCatalog.DetectLanguageCode("你好世界") == "zh-Hans" &&
    TranslationCatalog.DetectLanguageCode("Hello world") == "en" &&
    TranslationCatalog.DetectLanguageCode("こんにちは世界") == "ja" &&
    TranslationCatalog.DetectLanguageCode("안녕하세요") == "ko",
    "翻译语种检测准确识别中英日韩");

Require(TranslationCatalog.ResolveTargetLanguage("auto", "你好世界") == "en" &&
    TranslationCatalog.ResolveTargetLanguage("auto", "Hello world") == "zh-Hans" &&
    TranslationCatalog.ResolveTargetLanguage("ja", "Hello world") == "ja",
    "自动目标语言在中英之间智能互译，显式目标语言保持不变");

Require(TranslationProtocol.BaiduSignature("2015063000000001", "apple", "1435660288", "12345678") ==
    "f89f9594663708c1605f3d736d01d2d4",
    "百度翻译 MD5 签名与官方测试向量一致");

Require(TranslationProtocol.YoudaoTruncateInput("short") == "short" &&
    TranslationProtocol.YoudaoTruncateInput("1234567890ABCDEFGHIJ12345") == "123456789025FGHIJ12345" &&
    TranslationProtocol.YoudaoSignature("app", "hello", "salt", "1700000000", "secret").Length == 64,
    "有道翻译 v3 截断规则与 SHA-256 签名正确");

Require(TranslationProtocol.DeepLEndpoint(new TranslationApiProfile(), "abc:fx").Host == "api-free.deepl.com" &&
    TranslationProtocol.DeepLEndpoint(new TranslationApiProfile(), "abc-pro").Host == "api.deepl.com" &&
    TranslationProtocol.TencentAuthorization("id", "key", System.Text.Encoding.UTF8.GetBytes("{}"), 1700000000)
        .StartsWith("TC3-HMAC-SHA256 Credential=id/2023-11-14/tmt/tc3_request, SignedHeaders=content-type;host, Signature="),
    "DeepL Free/Pro 端点与腾讯云 TC3-HMAC-SHA256 鉴权头格式正确");

Require(TranslationProtocol.IsQwenMTModel("qwen-mt-plus") &&
    TranslationProtocol.IsQwenMTModel("Qwen-MT-Turbo") &&
    !TranslationProtocol.IsQwenMTModel("qwen-plus") &&
    TranslationProtocol.IsQwen3ThinkingModel("qwen3-8b") &&
    !TranslationProtocol.IsQwen3ThinkingModel("qwen-mt-plus"),
    "准确区分 qwen-mt 专用翻译模型与 qwen3 推理模型");

using (var qwenMtDoc = System.Text.Json.JsonDocument.Parse(
    TranslationProtocol.BuildModelTranslationPayload("Hello", "auto", "zh-Hans", "qwen-mt-plus", true)))
{
    var root = qwenMtDoc.RootElement;
    var msgs = root.GetProperty("messages");
    var opts = root.GetProperty("translation_options");
    Require(msgs.GetArrayLength() == 1 &&
        msgs[0].GetProperty("role").GetString() == "user" &&
        opts.GetProperty("source_lang").GetString() == "auto" &&
        opts.GetProperty("target_lang").GetString() == "Chinese" &&
        !root.TryGetProperty("enable_thinking", out _),
        "qwen-mt-* 构造单条 user 消息 + translation_options，不发 system 或 enable_thinking");
}

using (var qwen3Doc = System.Text.Json.JsonDocument.Parse(
    TranslationProtocol.BuildModelTranslationPayload("Hello", "en", "zh-Hant", "qwen3-14b", true)))
{
    var root = qwen3Doc.RootElement;
    Require(root.GetProperty("messages").GetArrayLength() == 2 &&
        root.GetProperty("messages")[0].GetProperty("role").GetString() == "system" &&
        root.TryGetProperty("enable_thinking", out var think) && !think.GetBoolean(),
        "qwen3 模型保留 system 提示并关闭 enable_thinking");
}

string merged = "";
foreach (var chunk in new[] { "你", "你好", "你好世界", "你好世界" })
    merged = TranslationProtocol.MergeStreamDelta(merged, chunk, deduplicateCumulative: true);
Require(merged == "你好世界" &&
    TranslationProtocol.MergeStreamDelta("你好", "世界", deduplicateCumulative: false) == "你好世界",
    "流式合并兼容 qwen-mt-plus 累计块去重与普通增量拼接");

Require(TranslationProtocol.ExtractApiErrorMessage("{\"error\":{\"message\":\"Invalid model name\"}}") == "Invalid model name" &&
    TranslationProtocol.ExtractApiErrorMessage("{\"message\":\"quota exceeded\"}") == "quota exceeded" &&
    TranslationProtocol.ExtractApiErrorMessage("not json") is null,
    "服务端错误响应提取真实 error.message");

Require(RapidOcrModelCatalog.SelectPack("") == RapidOcrLanguagePack.Chinese &&
    RapidOcrModelCatalog.SelectPack("zh-CN") == RapidOcrLanguagePack.Chinese &&
    RapidOcrModelCatalog.SelectPack("chi_sim+eng") == RapidOcrLanguagePack.Chinese &&
    RapidOcrModelCatalog.SelectPack("en") == RapidOcrLanguagePack.Latin &&
    RapidOcrModelCatalog.SelectPack("eng") == RapidOcrLanguagePack.Latin &&
    RapidOcrModelCatalog.SelectPack("en-US") == RapidOcrLanguagePack.Latin,
    "PP-OCRv5 语种路由正确区分中英混合与纯英文");

var mixedLine = RapidOcrModelCatalog.BuildLine(
    "手机号: 13800138000 (TapSnap)",
    new RectangleF(10, 20, 260, 20),
    [
        ("手", new RectangleF(10, 20, 14, 20)),
        ("机", new RectangleF(24, 20, 14, 20)),
        ("号", new RectangleF(38, 20, 14, 20)),
        (":", new RectangleF(52, 20, 6, 20)),
        ("1", new RectangleF(64, 20, 10, 20)),
        ("3", new RectangleF(74, 20, 10, 20)),
        ("8", new RectangleF(84, 20, 10, 20)),
        ("0", new RectangleF(94, 20, 10, 20)),
        ("0", new RectangleF(104, 20, 10, 20)),
        ("1", new RectangleF(114, 20, 10, 20)),
        ("3", new RectangleF(124, 20, 10, 20)),
        ("8", new RectangleF(134, 20, 10, 20)),
        ("0", new RectangleF(144, 20, 10, 20)),
        ("0", new RectangleF(154, 20, 10, 20)),
        ("0", new RectangleF(164, 20, 10, 20)),
        ("(", new RectangleF(180, 20, 8, 20)),
        ("TapSnap", new RectangleF(188, 20, 72, 20)),
        (")", new RectangleF(260, 20, 8, 20))
    ],
    offsetX: 100, offsetY: 50);
Require(mixedLine is not null &&
    mixedLine.Text == "手机号: 13800138000 (TapSnap)" &&
    mixedLine.BoundsFor(5, 11) == new RectangleF(164, 70, 110, 20) &&
    PrivacyRules.Match([mixedLine], new RecognitionSettings()).Any(match =>
        match.Label == "大陆手机号" && match.Bounds == new RectangleF(164, 70, 110, 20)),
    "PP-OCRv5 保留中英混排原文并精确映射隐私打码像素框");

string tempOcrRoot = Path.Combine(Path.GetTempPath(), "tapsnap-ocr-test-" + Guid.NewGuid().ToString("N"));
try
{
    string userDir = Path.Combine(tempOcrRoot, "user");
    string bundledDir = Path.Combine(tempOcrRoot, "bundled");
    Directory.CreateDirectory(userDir);
    Directory.CreateDirectory(bundledDir);
    File.WriteAllText(Path.Combine(bundledDir, RapidOcrModelCatalog.DetModelName), "det");
    File.WriteAllText(Path.Combine(bundledDir, RapidOcrModelCatalog.ClsModelName), "cls");
    File.WriteAllText(Path.Combine(bundledDir, RapidOcrModelCatalog.LatinRecModelName), "latin");
    File.WriteAllText(Path.Combine(bundledDir, RapidOcrModelCatalog.LatinDictName), "dict");

    Require(RapidOcrModelCatalog.Resolve("", userDir, bundledDir) is null &&
        RapidOcrModelCatalog.Resolve("eng", userDir, bundledDir) is { Pack: RapidOcrLanguagePack.Latin, IsBundled: true },
        "缺少中文识别模型时不误用拉丁模型识别中文，纯英文可直接使用内置拉丁模型");

    File.WriteAllText(Path.Combine(userDir, RapidOcrModelCatalog.ChineseRecModelName), "ch");
    File.WriteAllText(Path.Combine(bundledDir, RapidOcrModelCatalog.ChineseDictName), "ch-dict");
    Require(RapidOcrModelCatalog.Resolve("", userDir, bundledDir) is { Pack: RapidOcrLanguagePack.Chinese, IsBundled: false, IsServer: false },
        "支持用户目录中的中文识别模型与内置检测/字典文件组合解析");
    var mobile = RapidOcrModelCatalog.Resolve("", userDir, bundledDir)!;
    var supplement = RapidOcrModelCatalog.ResampledModels;
    File.WriteAllText(Path.Combine(userDir, supplement[0].Name), "rec6");
    Require(RapidOcrModelCatalog.ResolveResampled(mobile, userDir) is null, "增强模型缺少字典时保留 v5");
    File.WriteAllText(Path.Combine(userDir, supplement[1].Name), "dict6");
    Require(RapidOcrModelCatalog.ResolveResampled(mobile, userDir) is { } retryModels &&
        retryModels.DetPath == mobile.DetPath && retryModels.RecPath != mobile.RecPath &&
        retryModels.KeysPath != mobile.KeysPath && supplement.All(m => m.Sha256.Length == 64) &&
        RapidOcrModelCatalog.ResolveResampled(mobile with { IsServer = true }, userDir) is null &&
        RapidOcrModelCatalog.ResolveResampled(mobile with { Pack = RapidOcrLanguagePack.Latin }, userDir) is null,
        "仅中英 Mobile 可搭配独立增强模型及字典");

    File.WriteAllText(Path.Combine(userDir, RapidOcrModelCatalog.ServerDetModelName), "server-det");
    Require(RapidOcrModelCatalog.Resolve("", userDir, bundledDir) is { IsServer: false } partial &&
        partial.DetPath == Path.Combine(bundledDir, RapidOcrModelCatalog.DetModelName),
        "Server 下载中断时继续用完整的 Mobile，不能混用检测与识别模型");
    File.WriteAllText(Path.Combine(userDir, RapidOcrModelCatalog.ServerRecModelName), "server-rec");
    Require(RapidOcrModelCatalog.Resolve("", userDir, bundledDir) is { Pack: RapidOcrLanguagePack.Chinese, IsServer: true },
        "安装 PP-OCRv5 Server 模型后自动优先使用 Server 检测与识别模型");
    Require(RapidOcrModelCatalog.ServerModels.Select(entry => Path.GetFileName(entry.Url))
        .SequenceEqual(["ch_PP-OCRv5_det_server.onnx", "ch_PP-OCRv5_rec_server.onnx"]) &&
        RapidOcrModelCatalog.ServerModels.All(entry => entry.Sha256.Length == 64 && entry.Sha256.All(Uri.IsHexDigit)),
        "Server 下载路径和 SHA-256 清单与 RapidOCR v3.10.0 对齐");
    Require(RapidOcrModelCatalog.Resolve("en-US", userDir, bundledDir) is { IsServer: false, Pack: RapidOcrLanguagePack.Latin },
        "纯英文保持使用配套的 Latin 与 Mobile 检测器");

    var smallPlan = RapidOcrModelCatalog.ComputePreprocessPlan(320, 60, 2200);
    Require(smallPlan.Scale == 2 && smallPlan.Pad >= 12, "小图或窄条截图自动启用 2x 超分与安全留白");
    var mapped = RapidOcrModelCatalog.MapBoxFromPreprocessed(
        new RectangleF((10 + smallPlan.Pad) * 2, (5 + smallPlan.Pad) * 2, 80 * 2, 20 * 2),
        smallPlan, 320, 60);
    Require(Math.Abs(mapped.X - 10) < 0.01f && Math.Abs(mapped.Y - 5) < 0.01f &&
        Math.Abs(mapped.Width - 80) < 0.01f && Math.Abs(mapped.Height - 20) < 0.01f,
        "预处理缩放与留白后的识别框可精确逆映射回原图像素坐标");

    var visualRows = RapidOcrModelCatalog.OrderVisualLines([
        Line("右列内容", x: 180, y: 10),
        Line("左列标签", x: 20, y: 12),
        Line("第二行", x: 20, y: 44)
    ]);
    Require(visualRows.Select(l => l.Text).SequenceEqual(["左列标签", "右列内容", "第二行"]),
        "视觉行聚类按阅读顺序从左到右排列同行轻微错位的文本框");

    Require(RapidOcrLayout.DetectorLimit(880, 148) == 512 &&
        RapidOcrLayout.DetectorLimit(200, 144) <= 736 &&
        RapidOcrLayout.DetectorLimit(1000, 840) >= 1280,
        "窄条、小菜单与密集页面分开设置检测尺度");
    var faint = new int[256];
    faint[0] = faint[255] = 2;
    faint[52] = 9000;
    faint[90] = 996;
    Require(RapidOcrLayout.ContrastRange(faint, 380) == (52, 90) &&
        RapidOcrLayout.ContrastRange(faint, 0) == default &&
        RapidOcrLayout.ContrastRange(faint, 6000) == default,
        "分位拉伸忽略孤立亮点和暗点，平滑渐变与噪声不拉伸");
    Require(RapidOcrLayout.HasStrongContrast(faint), "大面积浅色背景也不能拉伸掉零星高对比文字");
    Require(!RapidOcrLayout.PreferEnhanced("", "字", 0, .61f, smoothed: true) &&
        RapidOcrLayout.PreferEnhanced("", "字", 0, .98f, smoothed: true) &&
        RapidOcrLayout.PreferEnhanced("", "字", 0, .61f, smoothed: false) &&
        RapidOcrLayout.PreferEnhanced("", "文字", 0, .61f, smoothed: true),
        "仅舍弃原图无检测且平滑后低置信的孤立单字，保留强单字及弱对比增强结果");
    Require(!RapidOcrLayout.PreferEnhanced("example.org/docs/release_42", "org", .82f, .99f) &&
        !RapidOcrLayout.PreferEnhanced("v1.2.12", "v1.2.72", .95f, .99f) &&
        !RapidOcrLayout.PreferEnhanced("example.org/a_b", "example.org/ab", .95f, .99f) &&
        RapidOcrLayout.PreferEnhanced("example org", "example.org/docs", .81f, .95f),
        "原图与增强图择优时拒绝缺行、改写可靠数字或删除符号的结果");
    faint[90] = 0;
    Require(RapidOcrLayout.ContrastRange(faint, 380) == default, "近乎纯色图不放大背景噪点");
    faint[215] = 996;
    Require(RapidOcrLayout.ContrastRange(faint, 380) == default, "清晰高对比度文字保留原像素");
    Require(RapidOcrLayout.NeedsSharpening(1200, 305) &&
        !RapidOcrLayout.NeedsSharpening(1200, 550) && !RapidOcrLayout.NeedsSharpening(40, 5),
        "只锐化有足够连续缓变边缘的模糊图，保留清晰边缘及像素块");
    Require(RapidOcrLayout.NeedsSmoothing([20000, 3000], [7000, 8000, 8000]) &&
        RapidOcrLayout.NeedsSmoothing([11000, 11000], [5000, 12000, 5000]) &&
        !RapidOcrLayout.NeedsSmoothing([10500, 11000], [7400, 7600, 6500]) &&
        !RapidOcrLayout.NeedsSmoothing([60, 10], [40, 15, 15]),
        "等距像素块边界才做平滑候选，清晰图和少量孤立边缘保持原样");
    Require(RapidOcrLayout.ShouldReadV6(true, 640, 200, [Line("abcdefgh")]) &&
        !RapidOcrLayout.ShouldReadV6(false, 640, 200, [Line("abcdefgh")]) &&
        !RapidOcrLayout.ShouldReadV6(true, 2400, 200, [Line("abcdefgh")]) &&
        !RapidOcrLayout.ShouldReadV6(true, 640, 200, [Line("a   1")]) &&
        !RapidOcrLayout.ShouldReadV6(true, 640, 200, []),
        "仅小图平滑路径且已有足量文字时才尝试额外识别，空白、短噪声与多块图跳过");
    var reliableLink = Line("docs.example.org/api/items");
    var reliableId = Line("编号 4831");
    var reliable = new HashSet<RecognizedLine> { reliableLink, reliableId };
    Require(RapidOcrLayout.AcceptV6([Line("文字识别测式通过")], [Line("文字识别测试通过")], reliable) &&
        !RapidOcrLayout.AcceptV6([reliableLink], [Line("docs.example.org/api/itens")], reliable) &&
        !RapidOcrLayout.AcceptV6([Line(reliableLink.Text)], [Line("==" + reliableLink.Text)], reliable) &&
        !RapidOcrLayout.AcceptV6([reliableId], [Line("编号 4832")], reliable) &&
        !RapidOcrLayout.AcceptV6([Line("订单 800386")], [Line("订单 8003869")], reliable) &&
        !RapidOcrLayout.AcceptV6([Line("第一段和第二段")], [Line("第一段")], reliable),
        "额外识别保护可信网址和数字，拒绝图标前缀与大幅缺字");
    int[] coverage = new int[50];
    coverage[10] = coverage[20] = coverage[30] = 90;
    Require(RapidOcrLayout.HasGridLines(coverage, 120) &&
        !RapidOcrLayout.HasGridLines(coverage, 200) &&
        !RapidOcrLayout.HasGridLines(Enumerable.Repeat(90, 50).ToArray(), 120),
        "只处理间隔分布且贯穿背景的多条网格线，不抹除短笔画或实体色块");
    Require(RapidOcrLayout.NeedsOriginal("sample.org/index7id=42", .97f) &&
        !RapidOcrLayout.NeedsOriginal("sample.org/index?id=42", .97f) &&
        !RapidOcrLayout.NeedsOriginal("id=42", .97f) &&
        !RapidOcrLayout.PreferEnhanced("sample.org/index?id=42", "sample.org/index7id=42", .97f, .99f),
        "增强后网址有赋值却缺少问号时回查原图，避免高分误改查询参数");
    var isolated = new RectangleF(38, 67, 21, 24);
    Require(RapidOcrLayout.NeedsConfirmation("字", .48f, isolated, 640, 360) &&
        !RapidOcrLayout.NeedsConfirmation("字", .95f, isolated, 640, 360) &&
        !RapidOcrLayout.NeedsConfirmation("字", .48f, isolated, 60, 94) &&
        !RapidOcrLayout.NeedsConfirmation("文字", .48f, isolated, 640, 360),
        "只复核大面积背景中的低分孤立字符，保留小选区和可靠单字");
    foreach (var (w, h) in new[] { (800, 80), (50, 1800), (2, 2200), (2200, 2), (2200, 2200),
             (999, 500), (2560, 1440), (900, 5400), (3840, 2160) })
    {
        var tiles = RapidOcrLayout.Tiles(w, h).ToArray();
        Require(tiles[0].Location == Point.Empty && tiles[^1].Right == w && tiles[^1].Bottom == h &&
            tiles.All(tile => tile.Width <= 2200 && tile.Height <= 2200 &&
                (tile.Width >= Math.Min(640, w) && tile.Height >= Math.Min(640, h))),
            $"大图按均衡的重叠块覆盖，不产生过窄尾块 {w}×{h}");
        foreach (var tile in tiles)
        {
            var plan = RapidOcrModelCatalog.ComputePreprocessPlan(tile.Width, tile.Height, 2200);
            static int Round32(double n) => Math.Max(32, (int)Math.Round(n / 32) * 32);
            int width = Round32((tile.Width + 2 * plan.Pad) * plan.Scale);
            int height = Round32((tile.Height + 2 * plan.Pad) * plan.Scale);
            if (width > height * 8) height = width / 4;
            float ratio = Math.Max(1, RapidOcrLayout.DetectorLimit(tile.Width, tile.Height) / (float)Math.Min(width, height));
            width = Round32((int)(ratio * width));
            height = Round32((int)(ratio * height));
            Require(Math.Max(width, height) <= 3584 && width * height <= 5 * 1024 * 1024,
                $"RapidOcrNet 的最终长边和像素数有界 {tile.Width}×{tile.Height}");
        }
    }
    Require(RapidOcrLayout.SameRun(new RectangleF(5, 8, 130, 16), new RectangleF(120, 9, 120, 16)) &&
        !RapidOcrLayout.SameRun(new RectangleF(5, 8, 130, 16), new RectangleF(140, 24, 120, 16)) &&
        !RapidOcrLayout.SameRun(new RectangleF(190, 8, 120, 16), new RectangleF(5, 8, 130, 16)) &&
        !RapidOcrLayout.SameRun(new RectangleF(5, 8, 130, 16), new RectangleF(190, 8, 120, 16)),
        "同行碎框可重读，相邻行与远距离表格列分开");
    Require(!RapidOcrLayout.Duplicate(new RectangleF(100, 10, 96, 16), new RectangleF(108, 10, 248, 16)) &&
        RapidOcrLayout.Duplicate(new RectangleF(108, 10, 96, 16), new RectangleF(106, 11, 248, 16)),
        "接缝两侧各有独有字符时重读而非丢弃较短框");
    var bands = RapidOcrLayout.Tiles(700, 2500).ToArray();
    Require(RapidOcrLayout.OwnsRow(bands[0], 2500, 1195) && !RapidOcrLayout.OwnsRow(bands[1], 2500, 1195) &&
        !RapidOcrLayout.OwnsRow(bands[0], 2500, 1305) && RapidOcrLayout.OwnsRow(bands[1], 2500, 1305) &&
        RapidOcrLayout.OwnsRow(bands[0], 2500, 1251) && RapidOcrLayout.OwnsRow(bands[1], 2500, 1249),
        "横缝处剔除半行，分界线附近的小幅定位差交给重叠框去重，避免两块都丢行");
    Require(RapidOcrLayout.MayMissEnding("文件复制完毕，请关闭窗口") &&
        !RapidOcrLayout.MayMissEnding("文件复制完毕，请关闭窗口。") &&
        !RapidOcrLayout.MayMissEnding("实付金额，合计 138.50元") &&
        !RapidOcrLayout.ShouldRetry("已处理 32 项，还剩 8 项", .999f, 0) &&
        !RapidOcrLayout.MayMissEnding("文件复制完毕") &&
        RapidOcrLayout.AcceptRetry(["文件复制完毕，请关闭窗口"], "文件复制完毕，请关闭窗口。", .999f, .99f, false, .98f) &&
        RapidOcrLayout.AcceptRetry(["文件复制完毕，", "请关闭窗口"], "文件复制完毕，请关闭窗口。", .92f, .92f, false, .80f) &&
        !RapidOcrLayout.AcceptRetry(["文件复制完毕，请关闭窗口"], "文件复制完成，请关闭窗口。", .999f, .99f, false, .98f) &&
        !RapidOcrLayout.AcceptRetry(["文件复制完毕，请关闭窗口"], "文件复制完毕，请关闭窗口。", .999f, .99f, false, .40f),
        "句末检查只接受高置信标点，不改动前文");
    Require(RapidOcrLayout.ShouldRetry("docs:some= org/page?idx=49", .985f, 0) &&
        RapidOcrLayout.AcceptRetry(["my.site. io/page_tec"], "my.site.io/page_tech", .96f, .996f, false) &&
        RapidOcrLayout.AcceptRetry(["docs:some= org/page?idx=49"], "docs.some.org/page?idx=49", .985f, .998f, false) &&
        !RapidOcrLayout.AcceptRetry(["docs:some= org/page?idx=49"], "docs.some.org/page?idx=46", .985f, .998f, false) &&
        !RapidOcrLayout.AcceptRetry(["docs:some= org/page?idx=49"], "docs.site.org/page?idx=49", .985f, .998f, false) &&
        !RapidOcrLayout.AcceptRetry(["part-one.local/file"], "part.one.local/file", .985f, .998f, false),
        "只恢复损坏的主机名分隔符，保护域名、路径、参数与合法连字符");
    RecognizedLine MixedLabel(string text, int gap) => new(text, new RectangleF(0, 0, 150, 20),
        [new("合计", new RectangleF(0, 0, 30, 20)), new("72", new RectangleF(30 + gap, 0, 20, 20)),
            new("元", new RectangleF(50 + 2 * gap, 0, 12, 20))]);
    var amount = MixedLabel("合计72元", 4);
    var spacedCopy = OcrTextDocument.From([amount]);
    Require(spacedCopy.CopyText(false) == "合计 72 元" && spacedCopy.CopyText(true) == "合计72元" &&
        spacedCopy.Paragraphs[0].Lines[0] == amount, "按段补空格不改写按行复制内容和表格关联");
    Require(RapidOcrLayout.RestoreSpacing(amount) == "合计 72 元" &&
        RapidOcrLayout.RestoreSpacing(MixedLabel("合计72元", 1)) == "合计72元" &&
        RapidOcrLayout.RestoreSpacing(MixedLabel("合计 72元", 4)) == "合计 72 元" &&
        amount.Text == "合计72元" && amount.BoundsFor(2, 2) == amount.Words[1].Bounds,
        "按词框间距恢复混排空格，不触碰紧排文本、原始行或数字定位");
    Require(RapidOcrLayout.ShouldRetry("订单 id_32", .85f, 0) &&
        !RapidOcrLayout.ShouldRetry("订单 id_32", .99f, 0) &&
        !RapidOcrLayout.ShouldRetry("普通正文", .85f, 0) &&
        !RapidOcrLayout.ShouldRetry("订单 id_32", .85f, 8),
        "只对低分技术行二次识别，限制密集数字表格的重试次数");
    Require(!RapidOcrLayout.AcceptRetry(["  send(a_b);"], "send(ab);", .9f, .99f, false) &&
        !RapidOcrLayout.AcceptRetry(["score=14302"], "score=14802", .9f, .99f, false) &&
        !RapidOcrLayout.AcceptRetry(["example.org/", "a_b?k=1"], "example.org/ab?k=1", .9f, .99f, false) &&
        RapidOcrLayout.AcceptRetry(["example.org/a_", "a_b?k=1"], "example.org/a_b?k=1", .99f, .98f, true),
        "重读保留缩进、连续数字和标点，重叠片段允许去重");
    Require(!RapidOcrLayout.AcceptRetry(["abc1234", "1234/xy"], "abc9999/xy", .91f, .99f, true) &&
        !RapidOcrLayout.AcceptRetry(["abc1234", "1234/xy"], "abc1234xy", .91f, .99f, true) &&
        !RapidOcrLayout.AcceptRetry(["a/b/c", "c/xy"], "abc/xy", .91f, .99f, true) &&
        RapidOcrLayout.AcceptRetry(["abc12345", "345678/xy"], "abc12345678/xy", .91f, .99f, true),
        "重叠框整行重读不可替换已有长数字或丢失斜杠");
    Require(!RapidOcrLayout.AcceptRetry(["操作完成，", "请关闭页面。"], "操作完成，请关闭页面", .97f, .99f, false) &&
        RapidOcrLayout.AcceptRetry(["操作完成，", "请关闭页面。"], "操作完成，请关闭页面。", .97f, .99f, false),
        "碎框重读不能丢失原有句末标点");
    Require(!RapidOcrLayout.AcceptRetry(["v1.2.12"], "v1.2.72", .9f, .99f, false) &&
        !RapidOcrLayout.AcceptRetry(["10.0.2.12"], "10.0.2.112", .9f, .99f, false) &&
        RapidOcrLayout.AcceptRetry(["ver1.2.12"], "Ver1.2.12", .9f, .99f, false),
        "单框技术行重读不可改写或增删短数字");
    Require(RapidOcrModelCatalog.BuildLine("  run(param_1);", new RectangleF(5, 5, 50, 15), null, 0, 0)?.Text == "  run(param_1);",
        "代码行保留缩进和原始标点");
    var wideBox = new RectangleF(16, 10, 600, 32);
    const string link = "example.org/reports/row_23";
    Require(RapidOcrLayout.MayContainLink("example.org/reports/ row_23", wideBox) &&
        !RapidOcrLayout.MayContainLink("curl example.org/reports/row_23", wideBox) &&
        !RapidOcrLayout.MayContainLink("/example.org/reports/row_23", wideBox) &&
        !RapidOcrLayout.MayContainLink("Label:example.org/reports/row_23", wideBox) &&
        !RapidOcrLayout.MayContainLink(link, new RectangleF(0, 0, 240, 24)),
        "只检查有断字迹象的长网址，不裁切命令、标签、目录或普通网址");
    Require(RapidOcrLayout.AcceptLink("example.org/reports/ row_23", link, false) &&
        RapidOcrLayout.AcceptLink("==" + link, link, true) &&
        RapidOcrLayout.AcceptLink("example.or/reports/row_23", link, true) &&
        !RapidOcrLayout.AcceptLink("==" + link, link, false) &&
        !RapidOcrLayout.AcceptLink("tag/" + link, link, true) &&
        !RapidOcrLayout.AcceptLink("example.org/reports/row_2", link, true) &&
        !RapidOcrLayout.AcceptLink("example.org/reports/row-23", link, true),
        "两个裁剪均支持的完整域名路径只允许补回漏字、剔除图标杂符或确认行内空格，保留原数字与路径符号");

    string manifestPath = Path.GetFullPath(
        Path.Combine(AppContext.BaseDirectory, "../../../../../TapSnap.Windows/Recognition/ocr-models.json"));
    Require(File.Exists(manifestPath), "可以定位到项目中的 PP-OCRv5 模型清单文件");
    var manifest = RapidOcrModelCatalog.LoadManifest(manifestPath);
    Require(manifest.Any(entry => entry.Name == RapidOcrModelCatalog.ChineseRecModelName && entry.Sha256.Length == 64 && entry.Required),
        "PP-OCRv5 模型清单包含有效的中文识别模型 SHA-256 校验值");
}
finally
{
    if (Directory.Exists(tempOcrRoot)) Directory.Delete(tempOcrRoot, true);
}

var standaloneMasked = PrivacyRules.Match([Line("联系 138****8888 / 310101********1234 / 6222 **** **** 1234")], new RecognitionSettings());
Require(standaloneMasked.Count == 3 &&
    standaloneMasked[0].Label == "大陆手机号" && standaloneMasked[0].ApplyAutomatically &&
    standaloneMasked[1].Label == "身份证号" && standaloneMasked[1].ApplyAutomatically &&
    standaloneMasked[2].Label == "银行卡号" && standaloneMasked[2].ApplyAutomatically,
    "无需显式字段标签即可自动识别脱敏手机号、身份证号和银行卡号");

var cloudSecrets = PrivacyRules.Match([Line("AKIAIOSFODNN7EXAMPLE LTAI5tMockAliyunKey1234 glpat-MockGitLabToken123456 sk_live_MockStripeSecret123456 https://open.feishu.cn/open-apis/bot/v2/hook/11111111-2222-3333-4444-555555555555")], new RecognitionSettings());
Require(cloudSecrets.Count == 5 && cloudSecrets.All(match => match.Label == "Token、API Key 和密钥" && match.ApplyAutomatically),
    "自动识别 AWS、阿里云、GitLab、Stripe 和飞书 Webhook 密钥");

var ipCases = PrivacyRules.Match([Line("网段 192.168.1.0/24 隧道 100.64.12.34 误识 192,168.99.20 列表 10, 20, 30, 40")], new RecognitionSettings());
Require(ipCases.Count == 3 && ipCases.All(match => match.Label == "内网 IP 和端口" && match.ApplyAutomatically),
    "支持 CIDR、CGNAT 与单处 OCR 逗号误识的内网 IP，且不误伤逗号数字列表");

var uiPlaceholders = PrivacyRules.Match([Line("密码: 忘记密码？  账号: 管理  密钥: 设置  地址: 未填写  Name: Optional")], new RecognitionSettings());
Require(uiPlaceholders.Count == 0, "过滤常见界面占位文案与操作按钮词，降低误报");

var indentedCard = PrivacyRules.Match([Line("银行卡号", x: 20, y: 10), Line("4111 1111 1111 1111", x: 52, y: 42)], new RecognitionSettings());
Require(indentedCard.Count == 1 && indentedCard[0].Label == "银行卡号" && indentedCard[0].ApplyAutomatically,
    "表单标签与下方带内边距缩进的输入框值可正确关联");
