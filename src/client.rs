use std::{
    fmt::Debug,
    io::{BufWriter, Write},
    path::PathBuf,
};

use aws_config::{default_provider::region, meta::region::RegionProviderChain, BehaviorVersion};
use aws_sdk_s3::{
    config::Region,
    error::SdkError,
    operation::{
        head_object::HeadObjectOutput,
        list_objects_v2::{ListObjectsV2Error, ListObjectsV2Output},
    },
};
use aws_smithy_http_client::{
    proxy::ProxyConfig,
    tls::{self, rustls_provider::CryptoMode},
    ConnectorBuilder,
};
use jiff::{tz::TimeZone, Timestamp, ZonedDateTime};

use crate::{
    ca_bundle,
    error::{AppError, Result},
    object::{BucketItem, DownloadObjectInfo, FileDetail, FileVersion, ObjectItem},
};

const DELIMITER: &str = "/";

pub enum AddressingStyle {
    Auto,
    Path,          // https://s3.region.amazonaws.com/bucket/key
    VirtualHosted, // https://bucket.s3.region.amazonaws.com/key
}

impl AddressingStyle {
    fn to_force_path_style(&self, endpoint_url: Option<&str>) -> bool {
        match self {
            AddressingStyle::Auto => endpoint_url.is_some(),
            AddressingStyle::Path => true,
            AddressingStyle::VirtualHosted => false,
        }
    }
}

pub struct Client {
    client: aws_sdk_s3::Client,
    region: String,
}

impl Debug for Client {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Client {{ region: {} }}", self.region)
    }
}

impl Client {
    pub async fn new(
        region: Option<String>,
        endpoint_url: Option<String>,
        profile: Option<String>,
        default_region_fallback: String,
        addressing_style: AddressingStyle,
        no_sign_request: bool,
        ca_bundle: Option<PathBuf>,
    ) -> anyhow::Result<Client> {
        let mut region_builder = region::Builder::default();
        if let Some(profile) = &profile {
            region_builder = region_builder.profile_name(profile);
        }
        let region_provider = RegionProviderChain::first_try(region.map(Region::new))
            .or_else(region_builder.build())
            .or_else(Region::new(default_region_fallback));

        let mut config_loader =
            aws_config::defaults(BehaviorVersion::latest()).region(region_provider);
        if no_sign_request {
            config_loader = config_loader.no_credentials();
        }
        if let Some(url) = &endpoint_url {
            config_loader = config_loader.endpoint_url(url);
        }
        if let Some(profile) = &profile {
            config_loader = config_loader.profile_name(profile);
        }
        if let Some(path) = ca_bundle::load_path(ca_bundle, profile.as_deref()).await {
            let tls_context = ca_bundle::tls_context(&path)?;
            let http_client = aws_smithy_http_client::Builder::new().build_with_connector_fn(
                move |settings, components| {
                    let mut connector = ConnectorBuilder::default()
                        .tls_provider(tls::Provider::Rustls(CryptoMode::AwsLc))
                        .tls_context(tls_context.clone())
                        .proxy_config(ProxyConfig::from_env());
                    connector.set_connector_settings(settings.cloned());
                    if let Some(components) = components {
                        connector.set_sleep_impl(components.sleep_impl());
                    }
                    connector.build()
                },
            );
            config_loader = config_loader.http_client(http_client);
        }
        let sdk_config = config_loader.load().await;

        let config_builder = aws_sdk_s3::config::Builder::from(&sdk_config)
            .force_path_style(addressing_style.to_force_path_style(sdk_config.endpoint_url()));
        let config = config_builder.build();

        let client = aws_sdk_s3::Client::from_conf(config);
        let region = sdk_config.region().unwrap().to_string();

        Ok(Client { client, region })
    }

    pub fn region(&self) -> &str {
        &self.region
    }

    pub async fn load_all_buckets(&self) -> Result<Vec<BucketItem>> {
        let list_buckets_result = self
            .client
            .list_buckets()
            .bucket_region(&self.region)
            .send()
            .await;
        let list_buckets_output =
            list_buckets_result.map_err(|e| AppError::new("Failed to load buckets", e))?;

        let buckets: Vec<BucketItem> = list_buckets_output
            .buckets()
            .iter()
            .map(|bucket| {
                let bucket_name = bucket.name().unwrap().to_string();
                let s3_uri = build_bucket_s3_uri(&bucket_name);
                let arn = build_bucket_arn(&bucket_name);
                let object_url = build_bucket_url(&self.region, &bucket_name);
                BucketItem {
                    name: bucket_name,
                    s3_uri,
                    arn,
                    object_url,
                }
            })
            .collect();

        if buckets.is_empty() {
            Err(AppError::msg("No buckets found"))
        } else {
            Ok(buckets)
        }
    }

    pub async fn load_bucket(&self, name: &str) -> Result<Vec<BucketItem>> {
        let s3_uri = build_bucket_s3_uri(name);
        let arn = build_bucket_arn(name);
        let object_url = build_bucket_url(&self.region, name);

        let bucket = BucketItem {
            name: name.to_string(),
            s3_uri,
            arn,
            object_url,
        };
        Ok(vec![bucket])
    }

    pub async fn load_objects(&self, bucket: &str, prefix: &str) -> Result<Vec<ObjectItem>> {
        let mut dirs_vec: Vec<Vec<ObjectItem>> = Vec::new();
        let mut files_vec: Vec<Vec<ObjectItem>> = Vec::new();

        let mut token: Option<String> = None;
        loop {
            let result = self
                .client
                .list_objects_v2()
                .bucket(bucket)
                .prefix(prefix)
                .delimiter(DELIMITER)
                .set_continuation_token(token)
                .send()
                .await;

            if let Err(SdkError::ServiceError(ref e)) = result {
                if let ListObjectsV2Error::NoSuchBucket(_) = e.err() {
                    return Err(AppError::msg(format!("Bucket '{bucket}' not found")));
                }
            }

            let output = result.map_err(|e| AppError::new("Failed to load objects", e))?;

            let dirs = objects_output_to_dirs(&self.region, bucket, &output);
            dirs_vec.push(dirs);

            let files = objects_output_to_files(&self.region, bucket, &output)?;
            files_vec.push(files);

            token = output.next_continuation_token().map(String::from);
            if token.is_none() {
                break;
            }
        }

        let di = dirs_vec.into_iter().flatten();
        let fi = files_vec.into_iter().flatten();
        Ok(di.chain(fi).collect())
    }

    pub async fn load_object_detail(
        &self,
        bucket: &str,
        key: &str,
        name: &str,
    ) -> Result<FileDetail> {
        let result = self
            .client
            .head_object()
            .bucket(bucket)
            .key(key)
            .send()
            .await;
        let output = result.map_err(|e| AppError::new("Failed to load object detail", e))?;

        let name = name.to_owned();
        let size_byte = output.content_length().unwrap() as usize;
        let last_modified = convert_datetime(output.last_modified().unwrap())?;
        let e_tag = output.e_tag().unwrap().trim_matches('"').to_string();
        let http_headers = object_http_headers(&output);
        let user_metadata = output
            .metadata()
            .into_iter()
            .flatten()
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect();
        let storage_class = output
            .storage_class()
            .map_or("", |s| s.as_str())
            .to_string();
        let key = key.to_owned();
        let s3_uri = build_object_s3_uri(bucket, &key);
        let arn = build_object_arn(bucket, &key);
        let object_url = build_object_url(&self.region, bucket, &key);
        Ok(FileDetail {
            name,
            size_byte,
            last_modified,
            e_tag,
            http_headers,
            user_metadata,
            storage_class,
            key,
            s3_uri,
            arn,
            object_url,
        })
    }

    pub async fn load_object_versions(&self, bucket: &str, key: &str) -> Result<Vec<FileVersion>> {
        let result = self
            .client
            .list_object_versions()
            .bucket(bucket)
            .prefix(key)
            .send()
            .await;
        let output = result.map_err(|e| AppError::new("Failed to load object versions", e))?;

        output
            .versions()
            .iter()
            .filter(|v| v.key() == Some(key))
            .map(|v| {
                let version_id = v.version_id().map(String::from);
                let size_byte = v.size().unwrap() as usize;
                let last_modified = convert_datetime(v.last_modified().unwrap())?;
                let e_tag = v.e_tag().unwrap().trim_matches('"').to_string();
                let is_latest = v.is_latest().unwrap();
                Ok(FileVersion {
                    version_id,
                    size_byte,
                    last_modified,
                    e_tag,
                    is_latest,
                })
            })
            .collect()
    }

    pub async fn download_object<W: std::io::Write + Send, F: Fn(usize) + Send>(
        &self,
        bucket: &str,
        key: &str,
        version_id: Option<String>,
        writer: &mut BufWriter<W>,
        f: F,
    ) -> Result<()> {
        let mut request = self.client.get_object().bucket(bucket).key(key);
        if let Some(version_id) = version_id {
            request = request.version_id(version_id);
        }

        let result = request.send().await;
        let output = result.map_err(|e| AppError::new("Failed to download object", e))?;

        let mut stream = output.body;
        let mut i = 0;
        let mut total_bytes = 0;
        while let Some(buf) = stream // buf: 32 KiB
            .try_next()
            .await
            .map_err(|e| AppError::new("Failed to collect body", e))?
        {
            writer.write_all(&buf).map_err(AppError::error)?;
            total_bytes += buf.len();

            // suppress too many calls (32 KiB * 32 = 1 MiB)
            if i >= 32 {
                f(total_bytes);
                i = 0;
            }
            i += 1;
        }
        f(total_bytes); // last call

        writer.flush().map_err(AppError::error)?;
        Ok(())
    }

    pub async fn list_all_download_objects(
        &self,
        bucket: &str,
        prefix: &str,
    ) -> Result<Vec<DownloadObjectInfo>> {
        let mut objs: Vec<DownloadObjectInfo> = Vec::new();

        let mut token: Option<String> = None;
        loop {
            let result = self
                .client
                .list_objects_v2()
                .bucket(bucket)
                .prefix(prefix)
                .set_continuation_token(token)
                .send()
                .await;
            let output = result.map_err(|e| AppError::new("Failed to list download objects", e))?;

            let os = output
                .contents()
                .iter()
                .map(|file| {
                    let key = file.key().unwrap().to_owned();
                    let size_byte = file.size().unwrap() as usize;
                    DownloadObjectInfo { key, size_byte }
                })
                .filter(|f| !f.key.ends_with('/')); // skip dummy empty object
            objs.extend(os);

            token = output.next_continuation_token().map(String::from);
            if token.is_none() {
                break;
            }
        }

        Ok(objs)
    }

    pub fn open_management_console_buckets(&self) -> Result<()> {
        let path = format!(
            "https://s3.console.aws.amazon.com/s3/buckets?region={}",
            self.region
        );
        open::that(path).map_err(AppError::error)
    }

    pub fn open_management_console_list(&self, bucket: &str, prefix: &str) -> Result<()> {
        let path = format!(
            "https://s3.console.aws.amazon.com/s3/buckets/{}?region={}&prefix={}",
            bucket, self.region, prefix
        );
        open::that(path).map_err(AppError::error)
    }

    pub fn open_management_console_object(&self, bucket: &str, prefix: &str) -> Result<()> {
        let path = format!(
            "https://s3.console.aws.amazon.com/s3/object/{}?region={}&prefix={}",
            bucket, self.region, prefix
        );
        open::that(path).map_err(AppError::error)
    }
}

fn object_http_headers(output: &HeadObjectOutput) -> Vec<(&'static str, String)> {
    [
        ("Content-Type", output.content_type()),
        ("Content-Encoding", output.content_encoding()),
        ("Content-Disposition", output.content_disposition()),
        ("Content-Language", output.content_language()),
        ("Cache-Control", output.cache_control()),
        ("Expires", output.expires_string()),
    ]
    .into_iter()
    .filter_map(|(name, value)| value.map(|value| (name, value.to_owned())))
    .collect()
}

fn objects_output_to_dirs(
    region: &str,
    bucket: &str,
    output: &ListObjectsV2Output,
) -> Vec<ObjectItem> {
    let objects = output.common_prefixes();
    objects
        .iter()
        .map(|dir| {
            let path = dir.prefix().unwrap();
            let paths = parse_path(path, true);
            let name = paths.last().unwrap().to_owned();

            let key = path.to_owned();
            let s3_uri = build_object_s3_uri(bucket, &key);
            let object_url = build_object_url(region, bucket, &key);

            ObjectItem::Dir {
                name,
                key,
                s3_uri,
                object_url,
            }
        })
        .filter(|f| !f.name().is_empty()) // skip dummy empty object
        .collect()
}

fn objects_output_to_files(
    region: &str,
    bucket: &str,
    output: &ListObjectsV2Output,
) -> Result<Vec<ObjectItem>> {
    let mut files = Vec::new();
    for file in output.contents() {
        let path = file.key().unwrap();
        let paths = parse_path(path, false);
        let name = paths.last().unwrap().to_owned();
        if name.is_empty() {
            continue; // skip dummy empty object
        }
        let size_byte = file.size().unwrap() as usize;
        let last_modified = convert_datetime(file.last_modified().unwrap())?;

        let key = file.key().unwrap().to_owned();
        let s3_uri = build_object_s3_uri(bucket, &key);
        let arn = build_object_arn(bucket, &key);
        let object_url = build_object_url(region, bucket, &key);
        let e_tag = file.e_tag().unwrap().trim_matches('"').to_string();

        files.push(ObjectItem::File {
            name,
            size_byte,
            last_modified,
            key,
            s3_uri,
            arn,
            object_url,
            e_tag,
        });
    }
    Ok(files)
}

fn parse_path(path: &str, dir: bool) -> Vec<String> {
    let ss: Vec<String> = path.split(DELIMITER).map(String::from).collect();
    if dir {
        let n = ss.len() - 1;
        ss.into_iter().take(n).collect()
    } else {
        ss
    }
}

fn convert_datetime(dt: &aws_sdk_s3::primitives::DateTime) -> Result<ZonedDateTime> {
    let timestamp = Timestamp::from_nanosecond(dt.as_nanos())
        .map_err(|e| AppError::new("Failed to convert object timestamp", e))?;
    Ok(timestamp.to_zoned_datetime(TimeZone::system()))
}

fn build_bucket_s3_uri(bucket: &str) -> String {
    format!("s3://{bucket}/")
}

fn build_bucket_arn(bucket: &str) -> String {
    format!("arn:aws:s3:::{bucket}")
}

fn build_bucket_url(region: &str, bucket: &str) -> String {
    format!("https://{bucket}.s3.{region}.amazonaws.com/")
}

fn build_object_s3_uri(bucket: &str, key: &str) -> String {
    format!("s3://{bucket}/{key}")
}

fn build_object_arn(bucket: &str, key: &str) -> String {
    format!("arn:aws:s3:::{bucket}/{key}")
}

fn build_object_url(region: &str, bucket: &str, key: &str) -> String {
    format!("https://{bucket}.s3.{region}.amazonaws.com/{key}")
}

#[cfg(test)]
mod tests {
    use rstest::rstest;

    use super::*;

    #[rstest]
    #[case(0, 0, "1970-01-01T00:00:00Z")]
    #[case(-1, 999_999_999, "1969-12-31T23:59:59.999999999Z")]
    #[case(9_500_000_000, 123_456_789, "2271-01-16T16:53:20.123456789Z")]
    fn converts_object_timestamp(
        #[case] seconds: i64,
        #[case] nanoseconds: u32,
        #[case] expected: &str,
    ) {
        let dt = aws_sdk_s3::primitives::DateTime::from_secs_and_nanos(seconds, nanoseconds);
        let actual = convert_datetime(&dt).unwrap();

        assert_eq!(actual.timestamp().to_string(), expected);
    }

    #[test]
    fn object_headers_preserve_values_in_display_order() {
        let output = HeadObjectOutput::builder()
            .content_type("application/json")
            .content_encoding("gzip")
            .content_disposition(r#"attachment; filename="report.json""#)
            .content_language("ja")
            .cache_control("public, max-age=3600")
            .expires_string("Sun, 29 Nov 2026 12:00:00 GMT")
            .build();

        assert_eq!(
            object_http_headers(&output),
            [
                ("Content-Type", "application/json"),
                ("Content-Encoding", "gzip"),
                (
                    "Content-Disposition",
                    r#"attachment; filename="report.json""#
                ),
                ("Content-Language", "ja"),
                ("Cache-Control", "public, max-age=3600"),
                ("Expires", "Sun, 29 Nov 2026 12:00:00 GMT"),
            ]
            .map(|(name, value)| (name, value.to_owned()))
        );
    }

    #[test]
    fn object_headers_can_omit_content_type() {
        let output = HeadObjectOutput::builder().content_encoding("br").build();
        assert_eq!(
            object_http_headers(&output),
            [("Content-Encoding", "br".to_owned())]
        );
    }
}
