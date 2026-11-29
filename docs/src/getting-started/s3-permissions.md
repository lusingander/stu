# S3 Permissions

STU uses these read-only operations on Amazon S3 general purpose buckets.

| STU operation | S3 API | IAM action | Example resource |
| --- | --- | --- | --- |
| List buckets | `ListBuckets` | `s3:ListAllMyBuckets` | `*` |
| List objects | `ListObjectsV2` | `s3:ListBucket` | `arn:aws:s3:::example-bucket` |
| View object details | `HeadObject` | `s3:GetObject` | `arn:aws:s3:::example-bucket/*` |
| Preview or download a current object | `GetObject` | `s3:GetObject` | `arn:aws:s3:::example-bucket/*` |
| Download a bucket or directory recursively | `ListObjectsV2`, `GetObject` | `s3:ListBucket`, `s3:GetObject` | Bucket and object ARNs, respectively |
| List object versions | `ListObjectVersions` | `s3:ListBucketVersions` | `arn:aws:s3:::example-bucket` |
| Preview or download a selected version | `GetObject` with `versionId` | `s3:GetObjectVersion` | `arn:aws:s3:::example-bucket/*` |

## Single-bucket policy example

Run `stu --bucket example-bucket` to open the object list directly. This IAM policy allows browsing and reading current objects in that bucket. Replace `example-bucket` with your bucket name.

```json
{
  "Version": "2012-10-17",
  "Statement": [
    {
      "Effect": "Allow",
      "Action": "s3:ListBucket",
      "Resource": "arn:aws:s3:::example-bucket"
    },
    {
      "Effect": "Allow",
      "Action": "s3:GetObject",
      "Resource": "arn:aws:s3:::example-bucket/*"
    }
  ]
}
```

- To use the bucket list, also grant `s3:ListAllMyBuckets`.
- To view version history, add `s3:ListBucketVersions`. To preview or download a selected version, also add `s3:GetObjectVersion`.
- To limit access to a prefix, use the `s3:prefix` condition for listing and scope the object ARN to the same prefix. Start STU with `--bucket` and `--prefix`.
- Reading SSE-KMS encrypted objects also requires access to the AWS KMS key. See [SSE-KMS permissions](https://docs.aws.amazon.com/AmazonS3/latest/userguide/UsingKMSEncryption.html#kms-permissions).
