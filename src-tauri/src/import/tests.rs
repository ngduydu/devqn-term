use super::*;
use crate::store::merge;

/// Saves `text` under `name`, imports it and lists every session as "folder/name kind user@host:port".
fn run(name: &str, text: impl AsRef<[u8]>) -> (Vec<String>, Imported) {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join(name);
    fs::write(&p, text).unwrap();
    let i = load(p.to_str().unwrap()).unwrap();
    fn list(n: &[Node], at: &str, out: &mut Vec<String>) {
        for x in n {
            if x.kind == Kind::Folder {
                list(&x.children, &format!("{at}{}/", x.name), out)
            } else {
                out.push(format!("{at}{} {:?} {}@{}:{}", x.name, x.kind, x.user, x.host, x.port))
            }
        }
    }
    let mut v = vec![];
    list(&i.nodes, "", &mut v);
    assert_eq!(v.len(), i.count);
    assert!(!serde_json::to_string(&i.nodes).unwrap().contains("s3cret"), "a password was imported");
    (v, i)
}

const MOBA: &str = "[Bookmarks]\r\nSubRep=\r\nImgNum=42\r\nweb=#109#0%1.1.1.1%2222%root%%-1#MobaFont%10#0#\r\n[Bookmarks_1]\r\nSubRep=work\\win\r\n12 - Phòng= #91#4%2.2.2.2%3399%<default>%0#\r\nftp=#130#6%3.3.3.3%21%x%#\r\nwsl=#151#14%Ubuntu%%%#\r\n[Passwords]\r\nroot@1=#109#0%s3cret%22%s3cret%\r\n";

#[test]
fn mobaxterm() {
    let want = ["web Ssh root@1.1.1.1:2222", "work/win/12 - Phòng Rdp @2.2.2.2:3399", "work/win/ftp Ftp x@3.3.3.3:21"];
    let (v, i) = run("MobaXterm.ini", MOBA);
    assert_eq!((v, i.skipped), (want.map(String::from).to_vec(), 1));
    // The same file in a Windows code page
    assert_eq!(run("a.mxtsessions", MOBA.chars().map(|c| c as u32 as u8).collect::<Vec<_>>()).0, want);
}

#[test]
fn importing_twice_adds_nothing() {
    let mut s = vec![];
    assert_eq!(merge(&mut s, run("MobaXterm.ini", MOBA).1.nodes), (3, 0));
    assert_eq!(merge(&mut s, run("MobaXterm.ini", MOBA).1.nodes), (0, 3));
}

#[test]
fn putty_and_winscp_registry_export() {
    let t = "Windows Registry Editor Version 5.00\r\n\r\n[HKEY_CURRENT_USER\\Software\\SimonTatham\\PuTTY\\Sessions\\web%2001]\r\n\"HostName\"=\"deploy@10.0.0.1\"\r\n\"PortNumber\"=dword:00000898\r\n\"Protocol\"=\"ssh\"\r\n\"PublicKeyFile\"=\"C:\\\\k\\\\a.ppk\"\r\n[HKEY_CURRENT_USER\\Software\\Martin Prikryl\\WinSCP 2\\Sessions\\work/files]\r\n\"HostName\"=\"f\"\r\n\"UserName\"=\"u\"\r\n\"FSProtocol\"=dword:00000005\r\n\"Password\"=\"s3cret\"\r\n";
    let utf16: Vec<u8> = [0xFF, 0xFE].into_iter().chain(t.encode_utf16().flat_map(u16::to_le_bytes)).collect();
    let (v, i) = run("x.reg", utf16);
    assert_eq!(v, ["web 01 Ssh deploy@10.0.0.1:2200", "work/files Ftp u@f:21"]);
    assert_eq!(i.nodes[0].key_path, "C:\\k\\a.ppk");
}

#[test]
fn winscp_ini() {
    assert_eq!(
        run(
            "WinSCP.ini",
            "[Configuration]\nx=1\n[Sessions\\a%20b/c]\nHostName=h\nUserName=u%40x\nPortNumber=2222\nPassword=s3cret\n"
        )
        .0,
        ["a b/c Sftp u@x@h:2222"]
    );
}

#[test]
fn mremoteng() {
    let t = r#"<?xml version="1.0"?><mrng:Connections xmlns:mrng="http://mremoteng.org" FullFileEncryption="false"><Node Name="DC" Type="Container"><Node Name="s1" Type="Connection" Protocol="RDP" Hostname="h1" Port="3390" Username="admin" Domain="CORP" Password="s3cret" Descr="note"/><Node Name="s2" Type="Connection" Protocol="SSH2" Hostname="h2" Port="22" Username="root"/><Node Name="w" Type="Connection" Protocol="HTTP" Hostname="h3" Port="80"/></Node></mrng:Connections>"#;
    let (v, i) = run("confCons.xml", t);
    assert_eq!(v, ["DC/s1 Rdp CORP\\admin@h1:3390", "DC/s2 Ssh root@h2:22"]);
    assert_eq!((i.skipped, i.nodes[0].children[0].note.as_str()), (1, "note"));
}

#[test]
fn rdcman() {
    let t = "<?xml version=\"1.0\"?><RDCMan programVersion=\"2.7\"><file><properties><name>Lab</name></properties><group><properties><name>Web</name></properties><server><properties><displayName>One</displayName><name>w1</name></properties><logonCredentials inherit=\"None\"><userName>bob</userName><password>s3cret</password><domain>D</domain></logonCredentials><connectionSettings inherit=\"None\"><port>3391</port></connectionSettings></server></group><server><properties><name>w2</name></properties></server></file></RDCMan>";
    assert_eq!(run("a.rdg", t).0, ["Lab/Web/One Rdp D\\bob@w1:3391", "Lab/w2 Rdp @w2:3389"]);
}

#[test]
fn filezilla() {
    let t = "<?xml version=\"1.0\"?><FileZilla3><Servers><Folder expanded=\"1\">Khách&#xA;<Server><Host>f1</Host><Port>21</Port><Protocol>4</Protocol><User>u</User><Pass encoding=\"base64\">s3cret</Pass><Logontype>1</Logontype><Name>Site</Name></Server></Folder><Server><Host>f2</Host><Port>22</Port><Protocol>1</Protocol><User>v</User><Name>S</Name></Server></Servers></FileZilla3>";
    let (v, i) = run("sitemanager.xml", t);
    assert_eq!(v, ["Khách/Site Ftp u@f1:21", "S Sftp v@f2:22"]);
    assert!(i.nodes[0].children[0].opt.tls);
}

#[test]
fn securecrt() {
    let t = "<?xml version=\"1.0\"?><VanDyke version=\"3.0\"><key name=\"Sessions\"><key name=\"Lab\"><key name=\"r1\"><string name=\"Hostname\">10.1.1.1</string><string name=\"Protocol Name\">SSH2</string><string name=\"Username\">net</string><dword name=\"[SSH2] Port\">2022</dword></key></key></key></VanDyke>";
    assert_eq!(run("crt.xml", t).0, ["Lab/r1 Ssh net@10.1.1.1:2022"]);
}

#[test]
fn one_file_per_session() {
    let d = tempfile::tempdir().unwrap();
    fs::create_dir(d.path().join("prod")).unwrap();
    fs::write(d.path().join("prod/db.xsh"), "[CONNECTION]\nHost=9.9.9.9\nPort=22\nProtocol=SSH\n[CONNECTION:AUTHENTICATION]\nUserName=pg\nPassword=s3cret\n").unwrap();
    fs::write(
        d.path().join("x.remmina"),
        "[remmina]\nname=Desk\ngroup=Home/PC\nprotocol=VNC\nserver=[fe80::1]:5901\nusername=me\n",
    )
    .unwrap();
    fs::write(d.path().join("notes.txt"), "HostName=no").unwrap();
    let i = load(d.path().to_str().unwrap()).unwrap();
    assert_eq!((i.count, i.skipped), (2, 0));
    assert_eq!(
        (
            i.nodes[0].children[0].name.as_str(),
            i.nodes[1].children[0].children[0].host.as_str(),
            i.nodes[1].children[0].children[0].port
        ),
        ("db", "fe80::1", 5901)
    );
}

#[test]
fn rdp_file() {
    let (v, i) = run(
        "office pc.rdp",
        "screen mode id:i:2\r\nfull address:s:pc.example:3390\r\nusername:s:me\r\ndomain:s:D\r\ndrivestoredirect:s:*\r\n",
    );
    assert_eq!(v, ["office pc Rdp D\\me@pc.example:3390"]);
    assert!(i.nodes[0].opt.drives);
}

#[test]
fn openssh_config() {
    let t = "Host gw\n  HostName 1.2.3.4\n  User ops\n\nHost web db\n  HostName %h.internal\n  Port=2222\n  ProxyJump ops@gw\n  IdentityFile \"/keys/my key\"\n\nHost *\n  User fallback\n  Port 9\n";
    let (v, i) = run("config", t);
    assert_eq!(v, ["gw Ssh ops@1.2.3.4:9", "web Ssh fallback@web.internal:2222", "db Ssh fallback@db.internal:2222"]);
    assert_eq!((i.nodes[1].opt.jump.as_str(), i.nodes[1].key_path.as_str()), (i.nodes[0].id.as_str(), "/keys/my key"));
}

#[test]
fn csv_and_electerm() {
    assert_eq!(
        run("a.csv", "Name;Host;Port;User;Protocol;Folder\n\"a;b\";h1;;u;;x/y\nwin;h2;3389;;;\nbad;h3;;;gopher;\n").0,
        ["x/y/a;b Ssh u@h1:22", "win Rdp @h2:3389"]
    );
    assert_eq!(run("e.json", r#"{"bookmarkGroups":[{"title":"G","bookmarkIds":["1"]}],"bookmarks":[{"id":"1","title":"t","host":"h","port":22,"username":"u","password":"s3cret"}]}"#).0, ["G/t Ssh u@h:22"]);
}

#[test]
fn unknown_files_are_refused() {
    let d = tempfile::tempdir().unwrap();
    for (n, t) in [("a.xml", "<html/>"), ("b.txt", "hello"), ("c.json", "{}")] {
        fs::write(d.path().join(n), t).unwrap();
        assert!(load(d.path().join(n).to_str().unwrap()).is_err(), "{n}")
    }
}
