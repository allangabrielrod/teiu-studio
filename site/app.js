// Text in four languages, theme, menus and the download for the visitor's system.
// The markup in index.html holds {{name}} placeholders, filled from renderVals().
class DCLogic {
  props = {};
  state = {};
  setState(next) {
    Object.assign(this.state, next);
    render();
  }
}

class Component extends DCLogic {
componentDidMount() { this.esc = (e) => { if (e.key === 'Escape') this.setState({ menu: '' }); }; document.addEventListener('keydown', this.esc); }
componentWillUnmount() { document.removeEventListener('keydown', this.esc); clearTimeout(this.copyT); }
renderVals() {
const T = {"features": ["Features", "Recursos", "Funciones", "功能"], "databases": ["Databases", "Bancos", "Bases de datos", "数据库"], "download": ["Download", "Baixar", "Descargar", "下载"], "h1": ["One app for all your databases", "Um app para todos os seus bancos", "Una sola app para todas tus bases de datos", "一个应用，管理所有数据库"], "lead": ["Connect, query and manage PostgreSQL, MySQL, SQL Server, Oracle, MongoDB, Redis and Cassandra. Free, open source and no account needed.", "Conecte, consulte e administre PostgreSQL, MySQL, SQL Server, Oracle, MongoDB, Redis e Cassandra. Gratuito, de código aberto e sem precisar de conta.", "Conecta, consulta y administra PostgreSQL, MySQL, SQL Server, Oracle, MongoDB, Redis y Cassandra. Gratis, de código abierto y sin necesidad de cuenta.", "连接、查询和管理 PostgreSQL、MySQL、SQL Server、Oracle、MongoDB、Redis 和 Cassandra。免费、开源，无需账号。"], "other": ["Other systems", "Outros sistemas", "Otros sistemas", "其他系统"], "meta": ["Version __VERSION__ · early release · MIT license", "Versão __VERSION__ · versão inicial · licença MIT", "Versión __VERSION__ · versión inicial · licencia MIT", "版本 __VERSION__ · 早期版本 · MIT 许可证"], "shot": ["Teiú Studio with a PostgreSQL connection: object tree, SQL editor and result grid", "Teiú Studio com uma conexão PostgreSQL: árvore de objetos, editor SQL e resultados", "Teiú Studio con una conexión PostgreSQL: árbol de objetos, editor SQL y resultados", "Teiú Studio 的 PostgreSQL 连接：对象树、SQL 编辑器和结果表格"], "fh": ["Careful with production, quick with everything else", "Cuidado com produção, rapidez no resto", "Cuidado con producción, rapidez en todo lo demás", "对生产环境谨慎，其余一切快速"], "f1t": ["Production starts read-only", "Produção começa em somente leitura", "Producción empieza en solo lectura", "生产环境默认只读"], "f1": ["Writing has to be enabled, and destructive statements ask for confirmation.", "É preciso liberar a escrita, e comandos destrutivos pedem confirmação.", "Hay que habilitar la escritura, y las sentencias destructivas piden confirmación.", "写入需要手动启用，破坏性语句需要确认。"], "f2t": ["Your passwords stay with you", "Suas senhas ficam com você", "Tus contraseñas se quedan contigo", "密码留在你手中"], "f2": ["Connections stay on your computer and passwords go to the system password store.", "As conexões ficam no seu computador e as senhas vão para o cofre de senhas do sistema.", "Las conexiones se quedan en tu equipo y las contraseñas van al almacén de contraseñas del sistema.", "连接信息保存在你的电脑上，密码存入系统密码库。"], "f3t": ["See why a query is slow", "Descubra por que a consulta está lenta", "Descubre por qué una consulta es lenta", "找出查询变慢的原因"], "f3": ["Query plans and a profiler, on the engines that provide them.", "Planos de consulta e profiler, nos bancos que oferecem esses dados.", "Planes de consulta y profiler, en los motores que ofrecen esos datos.", "查询计划和性能分析器，适用于提供这些数据的数据库。"], "f4t": ["Backup and restore", "Backup e restauração", "Copia de seguridad y restauración", "备份与恢复"], "f4": ["On demand or scheduled, using each database’s own tools.", "Na hora ou agendado, usando as ferramentas do próprio banco.", "Al momento o programada, con las herramientas de cada base de datos.", "立即执行或定时执行，使用各数据库自带的工具。"], "f5t": ["AI access, on your terms", "IA com as suas regras", "IA con tus reglas", "AI 访问，由你决定"], "f5": ["Over MCP, each assistant gets only the databases and tools you allow. It is off by default.", "Via MCP, cada assistente recebe só os bancos e ferramentas que você liberar. Vem desligado.", "Por MCP, cada asistente recibe solo las bases y herramientas que permitas. Viene desactivado.", "通过 MCP，每个助手只能使用你允许的数据库和工具。默认关闭。"], "f6t": ["Feels like home", "Do seu jeito", "A tu gusto", "随你喜好"], "f6": ["Fifteen themes, in English, Português, Español or 简体中文.", "Quinze temas, em English, Português, Español ou 简体中文.", "Quince temas, en English, Português, Español o 简体中文.", "十五款主题，支持 English、Português、Español 和简体中文。"], "ch": ["What works with each database", "O que funciona em cada banco", "Qué funciona con cada base de datos", "各数据库支持的功能"], "cl": ["PostgreSQL is the most complete. Support for the others is partial for now.", "O PostgreSQL é o mais completo. O suporte aos demais ainda é parcial.", "PostgreSQL es la más completa. El soporte para las demás todavía es parcial.", "PostgreSQL 支持最完整，其他数据库目前为部分支持。"], "spec": ["Read the details and limits", "Veja os detalhes e limites", "Ver detalles y límites", "查看详情和限制"], "cdb": ["Database", "Banco", "Base de datos", "数据库"], "cdata": ["Browse and edit", "Ver e editar", "Ver y editar", "浏览和编辑"], "ced": ["Query", "Consulta", "Consulta", "查询"], "cplan": ["Query plan", "Plano", "Plan", "查询计划"], "cprof": ["Profiler", "Profiler", "Profiler", "性能分析"], "cbak": ["Backup", "Backup", "Copia", "备份"], "yes": ["Yes", "Sim", "Sí", "支持"], "no": ["No", "Não", "No", "不支持"], "tables": ["Tables", "Tabelas", "Tablas", "表"], "docs": ["Documents", "Documentos", "Documentos", "文档"], "keys": ["Keys", "Chaves", "Claves", "键"], "filters": ["Find filters", "Filtros de busca", "Filtros de búsqueda", "查询过滤器"], "console": ["Console", "Console", "Consola", "控制台"], "slow": ["Slow log", "Slow log", "Slow log", "慢日志"], "trace": ["Tracing", "Tracing", "Trazado", "跟踪"], "dh": ["Install Teiú Studio __VERSION__", "Instale o Teiú Studio __VERSION__", "Instala Teiú Studio __VERSION__", "安装 Teiú Studio __VERSION__"], "dl": ["One command in your terminal, on every system.", "Um comando no terminal, em qualquer sistema.", "Un comando en la terminal, en cualquier sistema.", "任何系统，一条终端命令即可。"], "sums": ["Check your download with SHA256SUMS", "Confira o download com o SHA256SUMS", "Comprueba la descarga con SHA256SUMS", "使用 SHA256SUMS 校验下载"], "all": ["All releases", "Todas as versões", "Todas las versiones", "所有版本"], "oh": ["Step by step", "Passo a passo", "Paso a paso", "分步说明"], "ol": ["All you need is a terminal, or PowerShell on Windows.", "Você só precisa de um terminal, ou do PowerShell no Windows.", "Solo necesitas una terminal, o PowerShell en Windows.", "只需一个终端，Windows 上使用 PowerShell。"], "omac": ["Open the app once, then go to System Settings → Privacy & Security → Open Anyway.", "Abra o app uma vez, depois vá em Ajustes do Sistema → Privacidade e Segurança → Abrir Mesmo Assim.", "Abre la app una vez y luego ve a Ajustes del Sistema → Privacidad y seguridad → Abrir igualmente.", "先打开一次应用，然后前往“系统设置 → 隐私与安全性 → 仍要打开”。"], "owin": ["In the SmartScreen warning, choose More info → Run anyway.", "No aviso do SmartScreen, escolha Mais informações → Executar assim mesmo.", "En el aviso de SmartScreen, elige Más información → Ejecutar de todas formas.", "在 SmartScreen 警告中选择“更多信息 → 仍要运行”。"], "olin": ["For the AppImage, make the file executable with chmod +x.", "No AppImage, torne o arquivo executável com chmod +x.", "Para el AppImage, haz ejecutable el archivo con chmod +x.", "对于 AppImage，请用 chmod +x 赋予可执行权限。"], "early": ["This is an early version, so far tested on macOS only. Read-only mode is not a permission system: for a real guarantee, connect with a database user that cannot write.", "Esta é uma versão inicial, testada até agora só no macOS. O modo somente leitura não é um sistema de permissões: para uma garantia real, conecte com um usuário do banco que não possa escrever.", "Esta es una versión inicial, probada hasta ahora solo en macOS. El modo de solo lectura no es un sistema de permisos: para una garantía real, conéctate con un usuario de la base que no pueda escribir.", "这是早期版本，目前仅在 macOS 上测试过。只读模式并不是权限系统：如需真正的保障，请使用无写入权限的数据库用户连接。"], "foot": ["Made with a tegu lizard", "Feito com um lagarto teiú", "Hecho con un lagarto teiú", "与一只泰加蜥蜴一起打造"], "changes": ["Changelog", "Novidades", "Novedades", "更新日志"], "dmac": ["Download for macOS", "Baixar para macOS", "Descargar para macOS", "下载 macOS 版"], "dwin": ["Download for Windows", "Baixar para Windows", "Descargar para Windows", "下载 Windows 版"], "dlin": ["Download for Linux", "Baixar para Linux", "Descargar para Linux", "下载 Linux 版"], "dany": ["See downloads", "Ver downloads", "Ver descargas", "查看下载"], "nmac": ["Apple silicon (.dmg).", "Apple silicon (.dmg).", "Apple silicon (.dmg).", "Apple 芯片 (.dmg)。"], "intel": ["Intel Mac? Get this one", "Mac com Intel? Baixe este", "¿Mac con Intel? Descarga este", "Intel 芯片的 Mac？下载此版本"], "nwin": ["64-bit installer (.exe).", "Instalador de 64 bits (.exe).", "Instalador de 64 bits (.exe).", "64 位安装程序 (.exe)。"], "warm": ["Windows on ARM? Get this one", "Windows em ARM? Baixe este", "¿Windows en ARM? Descarga este", "ARM 版 Windows？下载此版本"], "nlin": ["64-bit AppImage.", "AppImage de 64 bits.", "AppImage de 64 bits.", "64 位 AppImage。"], "ldeb": ["Prefer .deb or .rpm?", "Prefere .deb ou .rpm?", "¿Prefieres .deb o .rpm?", "想要 .deb 或 .rpm？"], "nany": ["Teiú Studio runs on macOS, Windows and Linux computers.", "O Teiú Studio roda em computadores com macOS, Windows e Linux.", "Teiú Studio funciona en equipos con macOS, Windows y Linux.", "Teiú Studio 可在 macOS、Windows 和 Linux 电脑上运行。"], "more": ["Choose your file", "Escolha o arquivo", "Elige tu archivo", "选择文件"], "rec": ["Recommended for you", "Recomendado para você", "Recomendado para ti", "为你推荐"], "get": ["Download", "Baixar", "Descargar", "下载"], "also": ["Also as", "Também em", "También en", "其他格式"], "mac1": ["Open Terminal.", "Abra o Terminal.", "Abre Terminal.", "打开“终端”。"], "mac2": ["Paste this command and press Enter.", "Cole este comando e aperte Enter.", "Pega este comando y pulsa Enter.", "粘贴此命令并按回车。"], "mac3": ["Open Teiú Studio from Applications.", "Abra o Teiú Studio em Aplicativos.", "Abre Teiú Studio desde Aplicaciones.", "从“应用程序”中打开 Teiú Studio。"], "win1": ["Open PowerShell.", "Abra o PowerShell.", "Abre PowerShell.", "打开 PowerShell。"], "win2": ["Paste this command and press Enter.", "Cole este comando e aperte Enter.", "Pega este comando y pulsa Enter.", "粘贴此命令并按回车。"], "win3": ["Open Teiú Studio from the Start menu.", "Abra o Teiú Studio pelo menu Iniciar.", "Abre Teiú Studio desde el menú Inicio.", "从“开始”菜单打开 Teiú Studio。"], "lin1": ["Open a terminal.", "Abra um terminal.", "Abre una terminal.", "打开终端。"], "lin2": ["Paste this command. It may ask for your sudo password.", "Cole este comando. Ele pode pedir sua senha do sudo.", "Pega este comando. Puede pedir tu contraseña de sudo.", "粘贴此命令，可能会要求输入 sudo 密码。"], "lin3": ["Open Teiú Studio from the app menu. With the AppImage, run teiu-studio.", "Abra o Teiú Studio pelo menu de apps. Com o AppImage, execute teiu-studio.", "Abre Teiú Studio desde el menú de aplicaciones. Con el AppImage, ejecuta teiu-studio.", "从应用菜单打开 Teiú Studio；如使用 AppImage，请运行 teiu-studio。"], "copy": ["Copy", "Copiar", "Copiar", "复制"], "copied": ["Copied", "Copiado", "Copiado", "已复制"], "endh": ["Ready to try it?", "Pronto para experimentar?", "¿Listo para probarlo?", "准备好试试了吗？"], "endl": ["Free, open source and no account needed.", "Gratuito, de código aberto e sem precisar de conta.", "Gratis, de código abierto y sin necesidad de cuenta.", "免费、开源，无需账号。"], "proj": ["Project", "Projeto", "Proyecto", "项目"], "relz": ["Releases", "Versões", "Versiones", "发行版"], "theme": ["Theme", "Tema", "Tema", "主题"], "tauto": ["System", "Sistema", "Sistema", "跟随系统"], "tlight": ["Light", "Claro", "Claro", "浅色"], "tdark": ["Dark", "Escuro", "Oscuro", "深色"], "menu": ["Menu", "Menu", "Menú", "菜单"], "langl": ["Language", "Idioma", "Idioma", "语言"], "paste": ["Paste it in your terminal.", "Cole no seu terminal.", "Pégalo en tu terminal.", "粘贴到终端中运行。"], "winlink": ["On Windows? See the command", "Usa Windows? Veja o comando", "¿Usas Windows? Mira el comando", "使用 Windows？查看命令"], "sc1": ["Downloads the newest release and verifies its checksum", "Baixa a versão mais recente e confere o checksum", "Descarga la versión más reciente y verifica su checksum", "下载最新版本并校验其校验和"], "sc2": ["macOS: installs the app, which opens without the security warning", "macOS: instala o app, que abre sem o aviso de segurança", "macOS: instala la app, que se abre sin el aviso de seguridad", "macOS：安装应用，打开时不会出现安全警告"], "sc3": ["Linux: installs the .deb or .rpm with sudo, or else the AppImage", "Linux: instala o .deb ou .rpm com sudo, ou então o AppImage", "Linux: instala el .deb o .rpm con sudo, o si no el AppImage", "Linux：使用 sudo 安装 .deb 或 .rpm，否则使用 AppImage"], "see": ["Read the script first", "Ler o script antes", "Leer el script antes", "先查看脚本内容"], "endbtn": ["Install now", "Instalar agora", "Instalar ahora", "立即安装"], "pastew": ["Paste it in PowerShell.", "Cole no PowerShell.", "Pégalo en PowerShell.", "粘贴到 PowerShell 中运行。"], "unixlink": ["macOS or Linux? See the command", "Usa macOS ou Linux? Veja o comando", "¿Usas macOS o Linux? Mira el comando", "使用 macOS 或 Linux？查看命令"], "wc2": ["Picks the x64 or ARM installer for your computer", "Escolhe o instalador x64 ou ARM para o seu computador", "Elige el instalador x64 o ARM para tu equipo", "为您的电脑选择 x64 或 ARM 安装程序"], "wc3": ["Runs the installer", "Executa o instalador", "Ejecuta el instalador", "运行安装程序"], "manual": ["Or download the installer:", "Ou baixe o instalador:", "O descarga el instalador:", "或直接下载安装程序："]};
const LANGS = ['en', 'pt-BR', 'es', 'zh-CN'];
let saved = null; try { saved = localStorage.getItem('teiu-site-lang'); } catch (e) {}
const nav = (typeof navigator === 'undefined' ? '' : navigator.language || '').slice(0, 2);
const auto = { pt: 'pt-BR', es: 'es', zh: 'zh-CN' }[nav] || 'en';
const fixed = this.props.language && this.props.language !== 'auto' ? this.props.language : null;
const lang = (this.state && this.state.lang) || fixed || (LANGS.indexOf(saved) >= 0 ? saved : auto);
const n = LANGS.indexOf(lang);
const pick = (l) => () => { try { localStorage.setItem('teiu-site-lang', l); } catch (e) {} this.setState({ lang: l }); };
const t = {}; Object.keys(T).forEach((k) => { t[k] = T[k][n]; });
const ua = typeof navigator === 'undefined' ? '' : navigator.userAgent;
const found = /Android|iPhone|iPad|Mobile/.test(ua) ? 'other' : /Mac/.test(ua) ? 'macos' : /Win/.test(ua) ? 'windows' : /Linux/.test(ua) ? 'linux' : 'other';
const os = this.props.visitor && this.props.visitor !== 'auto' ? this.props.visitor : found;
const base = 'https://github.com/allangabrielrod/teiu-studio/releases/download/v__VERSION__/teiu-studio___VERSION___';
const main = {
  macos: { label: t.dmac, href: base + 'macos_arm64.dmg', note: t.nmac, alt: t.intel, altHref: base + 'macos_x64.dmg' },
  windows: { label: t.dwin, href: base + 'windows_x64.exe', note: t.nwin, alt: t.warm, altHref: base + 'windows_arm64.exe' },
  linux: { label: t.dlin, href: base + 'linux_x64.AppImage', note: t.nlin, alt: t.ldeb, altHref: '#download' },
  other: { label: t.dany, href: '#download', note: t.nany, alt: t.more, altHref: '#download' }
}[os];
const tab = (this.state && this.state.tab) || (os === 'other' ? 'macos' : os);
const extra = { isMac: os === 'macos', isWin: os === 'windows', isLin: os === 'linux', cMac: os === 'macos' ? 'on' : '', cWin: os === 'windows' ? 'on' : '', cLin: os === 'linux' ? 'on' : '' };
[['Mac','macos'],['Win','windows'],['Lin','linux']].forEach(([k, v]) => { extra['tab' + k] = () => this.setState({ tab: v }); extra['on' + k] = String(tab === v); extra['show' + k] = tab === v; });
extra.copyLabel = this.state && this.state.copied ? t.copied : t.copy;
extra.copy = () => {
  const done = () => { this.setState({ copied: true }); clearTimeout(this.copyT); this.copyT = setTimeout(() => this.setState({ copied: false }), 1800); };
  const old = () => { try { const a = document.createElement('textarea'); a.value = 'curl -fsSL https://teiu.studio/install.sh | sh'; document.body.appendChild(a); a.select(); const ok = document.execCommand('copy'); a.remove(); if (ok) done(); } catch (e) {} };
  try { navigator.clipboard.writeText('curl -fsSL https://teiu.studio/install.sh | sh').then(done, old); } catch (e) { old(); }
};
const copyW = () => {
  const done = () => { this.setState({ copiedW: true }); clearTimeout(this.copyWT); this.copyWT = setTimeout(() => this.setState({ copiedW: false }), 1800); };
  const old = () => { try { const a = document.createElement('textarea'); a.value = 'irm https://teiu.studio/install.ps1 | iex'; document.body.appendChild(a); a.select(); const ok = document.execCommand('copy'); a.remove(); if (ok) done(); } catch (e) {} };
  try { navigator.clipboard.writeText('irm https://teiu.studio/install.ps1 | iex').then(done, old); } catch (e) { old(); }
};
const script = os === 'macos' || os === 'linux';
Object.assign(extra, { isScript: script, isOther: !script && os !== 'windows', cScript: script ? 'on' : '', copyW, copyWLabel: this.state && this.state.copiedW ? t.copied : t.copy });
let kept = null; try { kept = localStorage.getItem('teiu-site-theme'); } catch (e) {}
const prop = this.props.theme && this.props.theme !== 'auto' ? this.props.theme : null;
const theme = (this.state && this.state.theme) || prop || (['auto', 'light', 'dark'].indexOf(kept) >= 0 ? kept : 'auto');
const th = { theme };
['auto', 'light', 'dark'].forEach((k) => { th['is_' + k] = String(theme === k); th['th_' + k] = () => { try { localStorage.setItem('teiu-site-theme', k); } catch (e) {} this.setState({ theme: k }); }; });
const menu = (this.state && this.state.menu) || '';
const toggle = (m) => () => this.setState({ menu: menu === m ? '' : m });
const mv = { code: ['EN', 'PT', 'ES', '中文'][n], openT: toggle('T'), openL: toggle('L'), openM: toggle('M'), closeM: () => this.setState({ menu: '' }), anyM: menu !== '' };
['En', 'Pt', 'Es', 'Zh'].forEach((k, i) => { mv['is' + k + 'b'] = n === i; });
['T', 'L', 'M'].forEach((m) => { mv['m' + m] = menu === m; mv['x' + m] = String(menu === m); });
['auto', 'light', 'dark'].forEach((k) => { mv['now_' + k] = theme === k; const go = th['th_' + k]; th['th_' + k] = () => { go(); this.setState({ menu: '' }); }; });
[['En', 'en'], ['Pt', 'pt-BR'], ['Es', 'es'], ['Zh', 'zh-CN']].forEach(([k, l]) => { mv['set' + k] = () => { pick(l)(); this.setState({ menu: '' }); }; });
return { ...mv, ...th, ...extra, t, lang, main, known: os !== 'other', mascot: 'teiu.svg', isEn: String(n === 0), isPt: String(n === 1), isEs: String(n === 2), isZh: String(n === 3), toEn: pick('en'), toPt: pick('pt-BR'), toEs: pick('es'), toZh: pick('zh-CN') };
}
}

const page = new Component();
const bindings = [];
const value = (path) => path.split('.').reduce((o, k) => o?.[k], page.vals);
const fill = (text) => text.replace(/\{\{\s*([\w.]+)\s*\}\}/g, (_, path) => value(path) ?? '');

function bind(node) {
  if (node.nodeType === Node.TEXT_NODE) {
    const text = node.data;
    if (text.includes('{{')) bindings.push(() => (node.data = fill(text)));
    return;
  }
  if (node.nodeType !== Node.ELEMENT_NODE) return;
  for (const { name, value: text } of [...node.attributes]) {
    if (name === 'data-click') {
      const path = text.slice(2, -2);
      node.addEventListener('click', () => value(path)());
    } else if (name === 'value' && node.localName === 'sc-if') {
      const path = text.slice(2, -2);
      bindings.push(() => (node.hidden = !value(path)));
    } else if (text.includes('{{')) {
      bindings.push(() => node.setAttribute(name, fill(text)));
    }
  }
  node.childNodes.forEach(bind);
}

function render() {
  page.vals = page.renderVals();
  bindings.forEach((apply) => apply());
  document.documentElement.lang = page.vals.lang;
}

bind(document.querySelector('.site'));
render();
page.componentDidMount();
document.documentElement.classList.add('ready');
