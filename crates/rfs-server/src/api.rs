use std::io;

use axum::{
    Json, Router,
    body::Body,
    extract::{Path as AxumPath, State},
    http::{StatusCode, header},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use tokio::net::TcpListener;
use tokio_util::io::ReaderStream;

use crate::filesystem::{FileSystem, FsError};

pub async fn serve(address: String, filesystem: FileSystem) -> io::Result<()> {
    let listener = TcpListener::bind(&address).await?;
    println!("rfs-server listening on {address}");
    axum::serve(listener, router(filesystem)).await
}

fn router(filesystem: FileSystem) -> Router {
    Router::new()
        .route("/list", get(list_root))
        .route("/list/{*path}", get(list))
        .route(
            "/files/{*path}",
            get(read_file).put(write_file).delete(delete_path),
        )
        .route("/mkdir/{*path}", post(make_directory))
        .with_state(filesystem)
}

async fn list_root(
    State(filesystem): State<FileSystem>,
) -> Result<Json<Vec<crate::model::Entry>>, StatusCode> {
    filesystem.list("").await.map(Json).map_err(to_status)
}

async fn list(
    State(filesystem): State<FileSystem>,
    AxumPath(path): AxumPath<String>,
) -> Result<Json<Vec<crate::model::Entry>>, StatusCode> {
    filesystem.list(&path).await.map(Json).map_err(to_status)
}

async fn read_file(
    State(filesystem): State<FileSystem>,
    AxumPath(path): AxumPath<String>,
) -> Result<Response, StatusCode> {
    let file = filesystem.open_file(&path).await.map_err(to_status)?;
    Ok((
        [(header::CONTENT_TYPE, "application/octet-stream")],
        Body::from_stream(ReaderStream::new(file)),
    )
        .into_response())
}

async fn write_file(
    State(filesystem): State<FileSystem>,
    AxumPath(path): AxumPath<String>,
    body: Body,
) -> Result<StatusCode, StatusCode> {
    filesystem
        .write_file(&path, body.into_data_stream())
        .await
        .map_err(to_status)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn make_directory(
    State(filesystem): State<FileSystem>,
    AxumPath(path): AxumPath<String>,
) -> Result<StatusCode, StatusCode> {
    filesystem.make_directory(&path).await.map_err(to_status)?;
    Ok(StatusCode::CREATED)
}

async fn delete_path(
    State(filesystem): State<FileSystem>,
    AxumPath(path): AxumPath<String>,
) -> Result<StatusCode, StatusCode> {
    filesystem.delete(&path).await.map_err(to_status)?;
    Ok(StatusCode::NO_CONTENT)
}

fn to_status(error: FsError) -> StatusCode {
    match error {
        FsError::BadRequest => StatusCode::BAD_REQUEST,
        FsError::NotFound => StatusCode::NOT_FOUND,
        FsError::Forbidden => StatusCode::FORBIDDEN,
        FsError::Conflict => StatusCode::CONFLICT,
        FsError::Internal => StatusCode::INTERNAL_SERVER_ERROR,
    }
}
