use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, BufReader},
    net::TcpStream,
};

pub(super) const TOKEN: &str = "synthetic-client-marker";

pub(super) async fn request(socket: &mut TcpStream) -> (String, Vec<u8>) {
    let mut stream = BufReader::new(socket);
    let mut head = String::new();
    let mut size = 0;
    loop {
        let mut line = String::new();
        assert!(stream.read_line(&mut line).await.unwrap() > 0);
        if line == "\r\n" {
            break;
        }
        if let Some(n) = line.to_ascii_lowercase().strip_prefix("content-length:") {
            size = n.trim().parse::<usize>().unwrap();
        }
        head.push_str(&line);
    }
    assert!(
        head.to_lowercase()
            .contains(&format!("authorization: bearer {TOKEN}\r\n"))
    );
    let mut body = vec![0; size];
    stream.read_exact(&mut body).await.unwrap();
    (head, body)
}
