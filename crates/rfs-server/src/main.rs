mod api;
mod config;
mod filesystem;
mod model;

#[tokio::main]
async fn main() -> std::io::Result<()> {
    let config = config::ServerConfig::from_env();
    let filesystem = filesystem::FileSystem::new(config.root).await?;
    api::serve(config.listen, filesystem).await
}
