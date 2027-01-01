use crate::*;

// ---------- F1: help by task, a page made here and opened in the default browser (no network) ----------
// Short steps for what a new user wants to do, as macOS' user guides and Office's help have them. The mouse way first,
// then the keys, each in `backticks` (a keycap on the page). The guide_page test holds keys and menu names to the real ones.

// Written over in %TEMP% each time (README's "Removing Grids" names it).
pub(crate) const GUIDE_FILE: &str = "grids-help.html";

type Pair = (&'static str, &'static str); // English, Korean

// (what you want to do, its steps)
pub(crate) const GUIDE: [(Pair, &[Pair]); 16] = [
    (
        ("Change how many panes there are", "패널 수와 배치 바꾸기"),
        &[
            (
                "Click the layout button at the left end of the top toolbar, then click a cell: 2 down and 3 across makes six panes.",
                "위쪽 도구줄 맨 왼쪽의 레이아웃 버튼을 누르고 칸을 누릅니다. 아래로 2칸, 옆으로 3칸이면 패널 6개가 됩니다.",
            ),
            (
                "For a different number of panes in each column, press and drag across the cells, or pick a ready-made layout below them. With the keyboard, hold Shift and press the arrow keys, or press 1–6 for a ready-made layout, then Enter.",
                "열마다 패널 수를 다르게 하려면 칸 위를 누른 채 끌거나, 칸 아래의 준비된 배치를 고릅니다. 키보드로는 Shift를 누른 채 방향키를 누르거나 1~6으로 준비된 배치를 고른 뒤 Enter를 누릅니다.",
            ),
            ("Drag the border between two panes to resize them. Double-click it to make them even.", "패널 사이 경계선을 끌면 크기가 바뀌고, 더블클릭하면 고르게 나뉩니다."),
            (
                "To split only the pane you're in, press `Alt+Shift+=` (side by side) or `Alt+Shift+-` (one above the other). `Ctrl+Shift+W` closes a pane.",
                "지금 패널만 나누려면 좌우는 `Alt+Shift+=`, 위아래는 `Alt+Shift+-`를 누릅니다. `Ctrl+Shift+W`는 패널을 닫습니다.",
            ),
        ],
    ),
    (
        ("Open a folder in another pane", "폴더를 다른 패널에서 열기"),
        &[
            ("Drag the folder onto the other pane's header, the bar with its address.", "폴더를 끌어서 다른 패널의 머리줄(주소가 있는 줄)에 놓습니다."),
            (
                "Or select the folder, click the ⇄ button in the pane's header (`Ctrl+M`) and pick the other pane. With the keys, press that pane's number.",
                "또는 폴더를 선택하고 패널 머리줄의 ⇄ 버튼(`Ctrl+M`)을 누른 뒤 다른 패널을 고릅니다. 키보드로는 그 패널의 번호를 누릅니다.",
            ),
        ],
    ),
    (
        ("Copy or move files to another pane", "다른 패널로 파일 복사·이동하기"),
        &[
            ("Open the two folders in two panes and select the files in one of them.", "두 패널에 두 폴더를 열고, 한쪽에서 파일을 선택합니다."),
            (
                "Drag them into the other pane. As in Explorer, they are moved on the same drive and copied to another one; hold `Ctrl` to copy or `Shift` to move.",
                "다른 패널로 끌어다 놓습니다. 탐색기처럼 같은 드라이브면 이동, 다른 드라이브면 복사됩니다. `Ctrl`을 누른 채 놓으면 복사, `Shift`를 누른 채 놓으면 이동입니다.",
            ),
            (
                "Or click the ⇄ button (`Ctrl+M`), choose copy or move, then the pane. With the keys, press `C` or `M`, then the pane's number.",
                "또는 ⇄ 버튼(`Ctrl+M`)을 누르고 복사나 이동을 고른 뒤 패널을 고릅니다. 키보드로는 `C`나 `M`, 이어서 패널 번호를 누릅니다.",
            ),
            ("`Ctrl+Z` undoes it.", "`Ctrl+Z`를 누르면 되돌립니다."),
        ],
    ),
    (
        ("See what you can do with the selected files", "고른 파일로 할 수 있는 일 보기"),
        &[
            (
                "Select the files and press `Ctrl+.` (also near the top of the ⇄ button's menu). Only what fits them shows: smaller copies or one PDF for photos, unpacking for a ZIP.",
                "파일을 고르고 `Ctrl+.`을 누릅니다(⇄ 버튼 메뉴의 위쪽에도 있음). 사진이면 크기 줄인 사본이나 PDF로 묶기, ZIP이면 압축 풀기처럼 그 파일에 맞는 기능만 나옵니다.",
            ),
            ("Click one or press its number. With nothing selected, the list is about the folder itself.", "하나를 누르거나 그 번호를 누릅니다. 고른 것이 없으면 폴더에 쓰는 기능이 나옵니다."),
        ],
    ),
    (
        ("Use the keys you know from Total Commander", "Total Commander에서 쓰던 키 그대로 쓰기"),
        &[
            ("Turn on View > Total Commander keys. It is off at first.", "보기 > Total Commander 키로 쓰기를 켭니다. 처음에는 꺼져 있습니다."),
            (
                "In the file list, `F5` copies the selected files to the other pane and `F6` moves them. Grids first shows which pane and folder they go to; `Enter` goes ahead.",
                "파일 목록에서 `F5`는 선택한 파일을 다른 패널로 복사하고 `F6`은 이동합니다. 먼저 어느 패널의 어느 폴더로 가는지 보여 주고, `Enter`를 누르면 실행합니다.",
            ),
            (
                "`F4` edits a file, `F8` deletes to the Recycle Bin, `Tab` goes to the next pane and `Ctrl+R` refreshes. For the address bar, press `Ctrl+L`.",
                "`F4`는 파일 편집, `F8`은 휴지통으로 삭제, `Tab`은 다음 패널, `Ctrl+R`은 새로 고침입니다. 주소창은 `Ctrl+L`로 갑니다.",
            ),
        ],
    ),
    (
        ("Keep the folders you use often at hand", "자주 가는 폴더를 즐겨찾기에 두기"),
        &[
            ("Open the folder and click the star in the pane's header (`Ctrl+Shift+B`).", "폴더를 열고 패널 머리줄의 별을 누릅니다(`Ctrl+Shift+B`)."),
            ("To go there, click ★ on the top toolbar (`Ctrl+B`) and pick the folder.", "그 폴더로 갈 때는 위쪽 도구줄의 ★(`Ctrl+B`)을 누르고 폴더를 고릅니다."),
            ("To take it out, open the folder and click its star again.", "빼려면 그 폴더를 열고 별을 다시 누릅니다."),
        ],
    ),
    (
        ("Save this layout and open it again", "지금 배치를 저장하고 다시 열기"),
        &[
            (
                "Click the save button on the top toolbar (`Ctrl+S`) and type a name. After that, the same button saves over it.",
                "위쪽 도구줄의 저장 버튼(`Ctrl+S`)을 누르고 이름을 적습니다. 그다음부터는 같은 버튼이 그 이름에 덮어씁니다.",
            ),
            ("To open it again, click the load button (`Ctrl+O`) and pick its card.", "다시 열 때는 불러오기 버튼(`Ctrl+O`)을 누르고 카드를 고릅니다."),
            ("For one more layout, click the load button and choose “+ Save as new”.", "배치를 하나 더 저장하려면 불러오기 버튼을 누르고 “+ 새 이름으로 저장”을 고릅니다."),
            (
                "Without saving, too, Grids starts with the layout and folders you left.",
                "저장하지 않아도 다음에 켜면 마지막에 쓰던 배치와 폴더가 그대로 열립니다.",
            ),
        ],
    ),
    (
        ("Find a file by its name", "이름으로 파일 찾기"),
        &[
            (
                "Click the filter box in the pane's header (`Ctrl+F`) and type part of the name, or an ending such as *.pdf. Only the files that match stay, along with the folders.",
                "패널 머리줄의 필터 칸(`Ctrl+F`)을 누르고 이름 일부나 *.pdf 같은 확장명을 칩니다. 맞는 파일만 남고 폴더는 그대로 보입니다.",
            ),
            ("To look in all its subfolders too, press `Shift+Enter` in the box. `Ctrl+Shift+J` goes to the folder of the file selected in the results, and `Alt+←` goes back.", "하위 폴더까지 모두 찾으려면 필터 칸에서 `Shift+Enter`를 누릅니다. 결과에서 파일을 고르고 `Ctrl+Shift+J`를 누르면 그 파일이 있는 폴더로 가고, `Alt+←`를 누르면 돌아옵니다."),
            ("To see everything again, press `Ctrl+F`, then `Esc`.", "다시 모두 보려면 `Ctrl+F`를 누르고 `Esc`를 누릅니다."),
            ("With the program Everything running, `Ctrl+Shift+F` searches the whole PC.", "Everything 프로그램이 켜져 있으면 `Ctrl+Shift+F`로 PC 전체에서 찾습니다."),
        ],
    ),
    (
        ("Find a file by the text inside it", "파일 내용으로 찾기"),
        &[
            ("Open the folder to search in and press `Alt+F7` (also in the ⇄ button's menu).", "찾을 폴더를 열고 `Alt+F7`을 누릅니다(⇄ 버튼의 메뉴에도 있음)."),
            ("Type a word that is in the file. The subfolders are searched too, and each file shows with the line found.", "파일 안에 있는 낱말을 칩니다. 하위 폴더까지 찾고, 파일마다 찾은 줄을 보여 줍니다."),
            ("Pick a file with `↑` / `↓` and press `Enter` to see it selected in the pane.", "`↑` / `↓`로 파일을 고르고 `Enter`를 누르면 패널에서 그 파일이 선택됩니다."),
            ("Text, Word, Excel, PowerPoint and Hangul files are searched; PDF files aren't.", "텍스트·워드·엑셀·파워포인트·한글 파일을 찾고, PDF 파일은 찾지 않습니다."),
        ],
    ),
    (
        ("Look at a file without opening it", "파일을 열지 않고 미리보기"),
        &[
            ("Click the file and press `Space` or `F3`.", "파일을 누르고 `Space`나 `F3`을 누릅니다."),
            (
                "The arrow keys go to the previous or next file. So does the mouse wheel, in a long text once you've scrolled to its end.",
                "방향키로 이전·다음 파일을 봅니다. 마우스 휠로도 넘어가며, 긴 글에서는 끝까지 내린 뒤에 넘어갑니다.",
            ),
            (
                "To find a word in its text, press `Ctrl+F` and type it; `Enter` goes to the next place. To have the text read aloud, click the speaker at the top right or press `Ctrl+R`. Do it again to stop.",
                "글에서 낱말을 찾으려면 `Ctrl+F`를 누르고 칩니다. `Enter`를 누르면 다음 자리로 갑니다. 글을 소리로 들으려면 오른쪽 위의 스피커를 누르거나 `Ctrl+R`을 누릅니다. 다시 누르면 멈춥니다.",
            ),
            ("Click × or press `Esc` to close it.", "×를 누르거나 `Esc`를 누르면 닫힙니다."),
        ],
    ),
    (
        ("Rename many files at once", "여러 파일 이름 한꺼번에 바꾸기"),
        &[
            ("Select the files and press `Ctrl+Shift+R`. With none selected, it takes every file in the folder.", "파일을 선택하고 `Ctrl+Shift+R`을 누릅니다. 선택한 것이 없으면 폴더의 모든 파일이 대상입니다."),
            ("Add rules, such as replacing words, numbering or adding a date. The preview shows the new names right away.", "낱말 바꾸기, 번호, 날짜 같은 규칙을 추가합니다. 바뀔 이름이 미리보기에 바로 나옵니다."),
            ("Click “Rename” (`Ctrl+Enter`). “Undo” in the same window puts the old names back.", "“이름 바꾸기”(`Ctrl+Enter`)를 누릅니다. 같은 창의 “되돌리기”로 원래 이름으로 돌릴 수 있습니다."),
        ],
    ),
    (
        ("Compare two folders", "두 폴더 비교하기"),
        &[
            (
                "Open the two folders in two panes and press `Shift+F2` in one (also in the ⇄ button's menu). With more than two panes, pick the other one by its number.",
                "두 패널에 두 폴더를 열고 한쪽에서 `Shift+F2`를 누릅니다(⇄ 버튼의 메뉴에도 있음). 패널이 셋 이상이면 비교할 패널을 번호로 고릅니다.",
            ),
            ("The files that are only on one side or newer there are selected in both panes. Subfolders aren't compared.", "한쪽에만 있거나 더 새 파일이 양쪽 패널에서 선택됩니다. 하위 폴더는 비교하지 않습니다."),
            ("To copy them across, click the ⇄ button (`Ctrl+M`), choose copy, then the other pane.", "반대쪽으로 복사하려면 ⇄ 버튼(`Ctrl+M`)을 누르고 복사를 고른 뒤 다른 패널을 고릅니다."),
            (
                "To clear a backup of files you've since deleted or renamed in the original, subfolders included: in the backup's pane click ⇄, choose “Remove what the original pane no longer has”, then the original's pane. It shows what it found and asks first. If files were only moved or renamed there, choose “Move files here the way the original pane moved or renamed them” first: nothing is copied again.",
                "원본에서 지웠거나 이름을 바꾼 파일이 백업에 남아 있으면 하위 폴더까지 한 번에 정리할 수 있습니다. 백업 패널에서 ⇄를 누르고 “이 폴더에서 원본 패널에 없는 것 지우기”를 고른 뒤 원본 패널을 고릅니다. 찾은 것을 보여 주고 먼저 물어봅니다. 원본에서 옮기거나 이름만 바꾼 파일이 있으면 먼저 “원본 패널에서 옮기거나 이름 바꾼 파일, 여기서도 똑같이 옮기기”를 고릅니다. 다시 복사하지 않고 백업 안에서 자리만 맞춥니다.",
            ),
        ],
    ),
    (
        ("Make a ZIP or unpack one", "압축하기·압축 풀기"),
        &[
            ("To make one, select the files and folders and press `Alt+F5`. The ZIP appears in the same folder.", "압축하려면 파일과 폴더를 선택하고 `Alt+F5`를 누릅니다. 같은 폴더에 ZIP이 생깁니다."),
            ("To unpack, select the ZIP and press `Alt+F9`. Its contents go into a folder next to it.", "풀려면 ZIP 파일을 선택하고 `Alt+F9`를 누릅니다. 내용이 바로 옆의 폴더에 풀립니다."),
            ("Both are in the ⇄ button's menu (`Ctrl+M`) too, where you can choose another pane's folder instead.", "둘 다 ⇄ 버튼의 메뉴(`Ctrl+M`)에도 있고, 거기서는 다른 패널의 폴더로 보낼 수도 있습니다."),
        ],
    ),
    (
        ("Find what takes up space", "용량을 많이 차지하는 폴더 찾기"),
        &[
            ("Open a folder or drive and press `Ctrl+Shift+U` (also in the ⇄ button's menu).", "폴더나 드라이브를 열고 `Ctrl+Shift+U`를 누릅니다(⇄ 버튼의 메뉴에도 있음)."),
            ("The biggest come first. `→` goes into a folder and `←` back up.", "큰 것부터 나옵니다. `→`는 폴더 안으로, `←`는 위로 갑니다."),
            ("`Enter` selects the item in the pane, where you can move or delete it.", "`Enter`를 누르면 패널에서 그 항목이 선택되어 옮기거나 지울 수 있습니다."),
        ],
    ),
    (
        ("Change the theme, language or text size", "테마·언어·글자 크기 바꾸기"),
        &[
            ("Light or dark: View > Light / dark theme. The View button is on the top toolbar (`F10`).", "밝게·어둡게: 보기 > 라이트/다크 테마. 보기 버튼은 위쪽 도구줄에 있습니다(`F10`)."),
            ("Language: View > 한국어 (Korean). Pick it again for English.", "언어: 보기 > 한국어 (Korean). 다시 고르면 영어로 바뀝니다."),
            (
                "Text size, in Grids only: View > Text size. For every app: in Windows, Settings > Accessibility > Text size; Grids follows it at once. For bigger buttons only: View > Bigger buttons.",
                "글자 크기: Grids만 키우려면 보기 > 글자 크기에서 고릅니다. 모든 앱을 함께 키우려면 Windows의 설정 > 접근성 > 텍스트 크기를 바꿉니다. Grids에도 바로 적용됩니다. 버튼만 키우려면 보기 > 큰 버튼을 켭니다.",
            ),
            ("In the quick preview, `Ctrl+=` and `Ctrl+-` make the text bigger and smaller.", "미리보기에서는 `Ctrl+=`와 `Ctrl+-`로 글자를 키우고 줄입니다."),
        ],
    ),
    (
        ("Use Grids with the keyboard or a screen reader", "키보드나 화면 낭독기로 쓰기"),
        &[
            (
                "`F6` goes from the file list to the address bar, filter, folder tree and toolbar; `Ctrl+Tab` to the next pane.",
                "`F6`은 파일 목록·주소창·필터·폴더 트리·도구줄 사이를, `Ctrl+Tab`은 다음 패널로 옮겨 갑니다.",
            ),
            (
                "Hold `Ctrl` for about a second to see each button's shortcut (View > Hold Ctrl to show shortcut hints).",
                "`Ctrl`을 1초쯤 누르고 있으면 버튼마다 단축키가 보입니다(보기 > Ctrl을 길게 눌러 단축키 보기).",
            ),
            ("`Ctrl+/` lists every shortcut. `Enter` on a row marked ▶ runs it.", "`Ctrl+/`는 모든 단축키 목록입니다. ▶가 붙은 줄에서 `Enter`를 누르면 바로 실행됩니다."),
            (
                "Screen readers read the folder and its number of items as you go. In the quick preview, `Tab` puts a caret in the text to read it line by line.",
                "폴더를 옮기면 화면 낭독기가 폴더 이름과 항목 수를 읽습니다. 미리보기에서 `Tab`을 누르면 글에 커서가 놓여 한 줄씩 읽을 수 있습니다.",
            ),
        ],
    ),
];

// Under the tasks: where the rest is.
pub(crate) const GUIDE_MORE: [Pair; 3] = [
    ("To try things without touching your own files: View > Practice folder.", "내 파일을 건드리지 않고 연습하려면 보기 > 연습 폴더를 고릅니다."),
    ("What is this button? In Grids, press `Shift+F1` and click it.", "이 버튼이 무엇인지 궁금하면 Grids에서 `Shift+F1`을 누르고 그 버튼을 누릅니다."),
    ("Every shortcut: press `Ctrl+/` in Grids.", "모든 단축키는 Grids에서 `Ctrl+/`를 누르면 나옵니다."),
];

// A line escaped, its `keys` as keycaps.
fn caps(t: &str) -> String {
    html_esc(t).split('`').enumerate().map(|(i, s)| if i % 2 == 1 { format!("<kbd>{s}</kbd>") } else { s.to_string() }).collect()
}

// The page: the tasks as links, then each with its steps, and the README online for the rest.
pub(crate) fn guide_html(ko: bool, ver: &str) -> String {
    let t = |p: Pair| if ko { p.1 } else { p.0 };
    let (lang, title, pick, more) = if ko { ("ko", "Grids 도움말", "무엇을 하려고 하나요?", "더 알아보기") } else { ("en", "Grids help", "What do you want to do?", "More") };
    let mut h = format!(
        "<!doctype html><html lang=\"{lang}\"><head><meta charset=\"utf-8\"><title>{title} {ver}</title><style>\n\
{PAGE_STYLE}\
li{{margin:.4em 0}}a{{color:#0b5cad}}@media (prefers-color-scheme:dark){{a{{color:#8ab4f8}}}}@media print{{a{{color:#000}}}}\n\
</style></head><body><h1>{title} · {ver}</h1>\n<h2>{pick}</h2>\n<ul>\n"
    );
    for (i, (task, _)) in GUIDE.iter().enumerate() {
        h += &format!("<li><a href=\"#t{i}\">{}</a></li>\n", html_esc(t(*task)));
    }
    h += "</ul>\n";
    for (i, (task, steps)) in GUIDE.iter().enumerate() {
        h += &format!("<h2 id=\"t{i}\">{}</h2>\n<ol>\n", html_esc(t(*task)));
        for s in *steps {
            h += &format!("<li>{}</li>\n", caps(t(*s)));
        }
        h += "</ol>\n";
    }
    h += &format!("<h2>{more}</h2>\n<ul>\n");
    for m in GUIDE_MORE {
        h += &format!("<li>{}</li>\n", caps(t(m)));
    }
    let (readme, all) = if ko { ("README.ko.md", "모든 기능 설명 (온라인, GitHub)") } else { ("README.md", "Every feature in detail (online, on GitHub)") };
    h + &format!("<li><a href=\"{HOME}/blob/main/{readme}\">{all}</a></li>\n</ul>\n</body></html>\n")
}
