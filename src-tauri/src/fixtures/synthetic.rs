//! Synthetic Tamil Nadu Cyber Crime Wing Evidence Dataset Generator.
//!
//! Strictly 100% fictitious synthetic test records — ZERO real citizen PII.
//! Generates Jio/Airtel/Vi/BSNL CDRs (CSV & XLSX), DoT 2021 IPDRs (IPv4/CGNAT/IPv6),
//! CAFs (CSV/XLSX/PDF), multi-bank statements (SBI CSV, HDFC XLSX, ICICI PDF),
//! a malformed-header file, a second cross-case dataset sharing suspect identifiers,
//! and a deterministic 100,000-row CDR CSV generator for the release benchmark.

use crate::error::{AppError, AppResult, ErrorCode};
use crate::fixtures::pdf_gen::write_text_pdf;
use rust_xlsxwriter::Workbook;
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};

/// Synthetic primary suspect identifiers shared across Case A and Case B for testing.
pub const SYNTHETIC_SUSPECT_PHONE: &str = "9840000101";
pub const SYNTHETIC_ASSOCIATE_PHONE: &str = "9840000102";
pub const SYNTHETIC_FORWARD_TARGET_PHONE: &str = "9840000199";
/// Valid 15-digit Luhn IMEI (`86123456789012` + check digit `7`).
pub const SYNTHETIC_SUSPECT_IMEI: &str = "861234567890127";
pub const SYNTHETIC_SUSPECT_IMSI: &str = "405869001234567";
pub const SYNTHETIC_SHARED_PUBLIC_IP: &str = "49.37.210.45";
pub const SYNTHETIC_SUSPECT_ACCOUNT: &str = "391045678901";

#[derive(Debug, Clone)]
pub struct SyntheticCaseAFiles {
    pub jio_cdr_csv: PathBuf,
    pub airtel_cdr_xlsx: PathBuf,
    pub vi_bsnl_cdr_csv: PathBuf,
    pub dot_ipdr_csv: PathBuf,
    pub caf_csv: PathBuf,
    pub caf_xlsx: PathBuf,
    pub caf_pdf: PathBuf,
    pub sbi_bank_csv: PathBuf,
    pub hdfc_bank_xlsx: PathBuf,
    pub icici_bank_pdf: PathBuf,
    pub bad_headers_csv: PathBuf,
}

#[derive(Debug, Clone)]
pub struct SyntheticCaseBFiles {
    pub jio_cdr_csv: PathBuf,
    pub dot_ipdr_csv: PathBuf,
    pub sbi_bank_csv: PathBuf,
}

#[derive(Debug, Clone)]
pub struct SyntheticCaseFixture {
    pub case_a_dir: PathBuf,
    pub case_b_dir: PathBuf,
    pub case_a: SyntheticCaseAFiles,
    pub case_b: SyntheticCaseBFiles,
}

#[derive(Debug, Clone)]
pub struct BenchmarkDatasetMeta {
    pub file_path: PathBuf,
    pub total_data_rows: usize,
    pub expected_valid_rows: usize,
    pub expected_rejected_rows: usize,
    pub expected_duplicate_rows: usize,
}

impl SyntheticCaseFixture {
    /// Generate both Case A and Case B synthetic evidence suites under `root_dir`.
    pub fn generate_into(root_dir: &Path) -> AppResult<Self> {
        let case_a_dir = root_dir.join("case_a_ccb_chennai");
        let case_b_dir = root_dir.join("case_b_cyber_coimbatore");
        std::fs::create_dir_all(&case_a_dir)?;
        std::fs::create_dir_all(&case_b_dir)?;

        let case_a = generate_case_a(&case_a_dir)?;
        let case_b = generate_case_b(&case_b_dir)?;

        Ok(Self {
            case_a_dir,
            case_b_dir,
            case_a,
            case_b,
        })
    }
}

fn generate_case_a(dir: &Path) -> AppResult<SyntheticCaseAFiles> {
    let jio_cdr_csv = dir.join("jio_cdr_case_a.csv");
    write_jio_cdr_case_a(&jio_cdr_csv)?;

    let airtel_cdr_xlsx = dir.join("airtel_cdr_case_a.xlsx");
    write_airtel_cdr_xlsx(&airtel_cdr_xlsx)?;

    let vi_bsnl_cdr_csv = dir.join("vi_bsnl_cdr_case_a.csv");
    write_vi_bsnl_cdr_csv(&vi_bsnl_cdr_csv)?;

    let dot_ipdr_csv = dir.join("dot_ipdr_case_a.csv");
    write_dot_ipdr_case_a(&dot_ipdr_csv)?;

    let caf_csv = dir.join("caf_subscribers_case_a.csv");
    write_caf_csv(&caf_csv)?;

    let caf_xlsx = dir.join("caf_subscribers_case_a.xlsx");
    write_caf_xlsx(&caf_xlsx)?;

    let caf_pdf = dir.join("caf_suspect_case_a.pdf");
    write_caf_pdf(&caf_pdf)?;

    let sbi_bank_csv = dir.join("sbi_statement_case_a.csv");
    write_sbi_bank_case_a(&sbi_bank_csv)?;

    let hdfc_bank_xlsx = dir.join("hdfc_statement_case_a.xlsx");
    write_hdfc_bank_xlsx(&hdfc_bank_xlsx)?;

    let icici_bank_pdf = dir.join("icici_statement_case_a.pdf");
    write_icici_bank_pdf(&icici_bank_pdf)?;

    let bad_headers_csv = dir.join("bad_headers_case_a.csv");
    write_bad_headers_csv(&bad_headers_csv)?;

    Ok(SyntheticCaseAFiles {
        jio_cdr_csv,
        airtel_cdr_xlsx,
        vi_bsnl_cdr_csv,
        dot_ipdr_csv,
        caf_csv,
        caf_xlsx,
        caf_pdf,
        sbi_bank_csv,
        hdfc_bank_xlsx,
        icici_bank_pdf,
        bad_headers_csv,
    })
}

fn generate_case_b(dir: &Path) -> AppResult<SyntheticCaseBFiles> {
    let jio_cdr_csv = dir.join("jio_cdr_case_b.csv");
    let cdr_content = format!(
        "Reliance Jio Infocomm Ltd - Synthetic CDR Extract\n\
         Circle: Tamil Nadu (Coimbatore LSA)\n\
         Case Ref: Cr.No. 88/2025 (Cyber-Coimbatore)\n\
         Calling Party,Called Party,Call Date,Call Time,Duration(Sec),Call Type,IMEI,IMSI,First Cell ID,Tower Location\n\
         +91-{SYNTHETIC_SUSPECT_PHONE},9840000250,18-11-2025,11:20:00,210,OUT,{SYNTHETIC_SUSPECT_IMEI},{SYNTHETIC_SUSPECT_IMSI},405-869-2101-55101,RS Puram Coimbatore\n\
         9840000250,{SYNTHETIC_SUSPECT_PHONE},18-11-2025,15:45:00,95,IN,869876543210123,405869009876543,405-869-2101-55102,Gandhipuram Coimbatore\n"
    );
    std::fs::write(&jio_cdr_csv, cdr_content)?;

    let dot_ipdr_csv = dir.join("dot_ipdr_case_b.csv");
    let ipdr_content = format!(
        "DoT Revised IPDR Format (16.11.2021) - Synthetic Extract\n\
         Case Ref: Cr.No. 88/2025\n\
         Subscriber ID,Private IP,Source Port,Public IP,NAT Port,Dest IP,Dest Port,Session Start,Session End,Data Volume (KB),IMEI,Cell ID\n\
         +91{SYNTHETIC_SUSPECT_PHONE},100.64.22.19,51234,{SYNTHETIC_SHARED_PUBLIC_IP},41234,185.199.108.153,443,18-11-2025 11:30:00,18-11-2025 11:45:00,1024,{SYNTHETIC_SUSPECT_IMEI},405-869-2101-55101\n"
    );
    std::fs::write(&dot_ipdr_csv, ipdr_content)?;

    let sbi_bank_csv = dir.join("sbi_statement_case_b.csv");
    let bank_content = format!(
        "State Bank of India - Synthetic Statement\n\
         Account Number: {SYNTHETIC_SUSPECT_ACCOUNT}\n\
         Txn Date,Description,Ref No./Cheque No.,Debit,Credit,Balance\n\
         18-11-2025 12:00:00,UPI/CR/432299887766/{SYNTHETIC_SUSPECT_PHONE}@ybl/COIMBATORE VICTIM,432299887766,,40000.00,120000.00\n"
    );
    std::fs::write(&sbi_bank_csv, bank_content)?;

    Ok(SyntheticCaseBFiles {
        jio_cdr_csv,
        dot_ipdr_csv,
        sbi_bank_csv,
    })
}

fn write_jio_cdr_case_a(path: &Path) -> AppResult<()> {
    // 4 metadata lines -> header is line 5 -> first data row is line 6!
    let lines = vec![
        "Reliance Jio Infocomm Ltd - Synthetic Law Enforcement CDR Extract".to_string(),
        "Circle: Tamil Nadu (Chennai LSA)".to_string(),
        "Case Reference: Cr.No. 42/2025 (CCB-Chennai)".to_string(),
        "Generated: 16-11-2025 09:00:00 IST".to_string(),
        "Calling Party,Called Party,Call Date,Call Time,Duration(Sec),Call Type,IMEI,IMSI,First Cell ID,Tower Location".to_string(),
        // Day 1 (10-11-2025): 2 calls
        format!("+91 {SYNTHETIC_SUSPECT_PHONE},{SYNTHETIC_ASSOCIATE_PHONE},10-11-2025,10:15:00,120,OUT,{SYNTHETIC_SUSPECT_IMEI},{SYNTHETIC_SUSPECT_IMSI},405-869-1001-31001,Adyar Chennai"),
        format!("{SYNTHETIC_ASSOCIATE_PHONE},{SYNTHETIC_SUSPECT_PHONE},10-11-2025,16:40:00,85,IN,861111111111114,405869002222222,405-869-1001-31002,T Nagar Chennai"),
        // Day 2 (11-11-2025): 2 calls
        format!("91{SYNTHETIC_SUSPECT_PHONE},9840000103,11-11-2025,11:05:00,60,OUT,{SYNTHETIC_SUSPECT_IMEI},{SYNTHETIC_SUSPECT_IMSI},405-869-1001-31001,Adyar Chennai"),
        format!("0{SYNTHETIC_SUSPECT_PHONE},{SYNTHETIC_ASSOCIATE_PHONE},11-11-2025,18:30:00,145,OUT,{SYNTHETIC_SUSPECT_IMEI},{SYNTHETIC_SUSPECT_IMSI},405-869-1001-31003,Velachery Chennai"),
        // Day 3 (12-11-2025): 2 calls
        format!("{SYNTHETIC_SUSPECT_PHONE},9840000104,12-11-2025,09:45:00,90,OUT,{SYNTHETIC_SUSPECT_IMEI},{SYNTHETIC_SUSPECT_IMSI},405-869-1001-31001,Adyar Chennai"),
        format!("9840000104,{SYNTHETIC_SUSPECT_PHONE},12-11-2025,17:20:00,75,IN,862222222222222,405869003333333,405-869-1001-31004,Guindy Chennai"),
        // Day 4 (13-11-2025): 2 calls
        format!("{SYNTHETIC_SUSPECT_PHONE},{SYNTHETIC_ASSOCIATE_PHONE},13-11-2025,12:10:00,110,OUT,{SYNTHETIC_SUSPECT_IMEI},{SYNTHETIC_SUSPECT_IMSI},405-869-1001-31001,Adyar Chennai"),
        format!("{SYNTHETIC_SUSPECT_PHONE},9840000105,13-11-2025,19:00:00,50,SMS_OUT,{SYNTHETIC_SUSPECT_IMEI},{SYNTHETIC_SUSPECT_IMSI},405-869-1001-31001,Adyar Chennai"),
        // Day 5 (14-11-2025): SPIKE DAY (10 valid non-dup calls) including NIGHT_ACTIVITY (02:00-04:00 IST), CALL_FORWARDING, and CALL_BANK_CORRELATION!
        format!("{SYNTHETIC_SUSPECT_PHONE},{SYNTHETIC_ASSOCIATE_PHONE},14-11-2025,02:15:00,180,OUT,{SYNTHETIC_SUSPECT_IMEI},{SYNTHETIC_SUSPECT_IMSI},405-869-1001-31001,Adyar Chennai"),
        format!("{SYNTHETIC_ASSOCIATE_PHONE},{SYNTHETIC_SUSPECT_PHONE},14-11-2025,02:45:00,240,IN,861111111111114,405869002222222,405-869-1001-31002,T Nagar Chennai"),
        format!("{SYNTHETIC_SUSPECT_PHONE},9840000106,14-11-2025,03:20:00,95,OUT,{SYNTHETIC_SUSPECT_IMEI},{SYNTHETIC_SUSPECT_IMSI},405-869-1001-31001,Adyar Chennai"),
        format!("{SYNTHETIC_SUSPECT_PHONE},{SYNTHETIC_FORWARD_TARGET_PHONE},14-11-2025,09:30:00,45,CF,{SYNTHETIC_SUSPECT_IMEI},{SYNTHETIC_SUSPECT_IMSI},405-869-1001-31001,Adyar Chennai"),
        format!("{SYNTHETIC_SUSPECT_PHONE},{SYNTHETIC_FORWARD_TARGET_PHONE},14-11-2025,11:15:00,60,CALL FORWARDING,{SYNTHETIC_SUSPECT_IMEI},{SYNTHETIC_SUSPECT_IMSI},405-869-1001-31001,Adyar Chennai"),
        // 10 mins before SBI credit at 14:25:00 IST
        format!("{SYNTHETIC_SUSPECT_PHONE},{SYNTHETIC_ASSOCIATE_PHONE},14-11-2025,14:15:00,310,OUT,{SYNTHETIC_SUSPECT_IMEI},{SYNTHETIC_SUSPECT_IMSI},405-869-1001-31001,Adyar Chennai"),
        // 5 mins before SBI rapid debit at 14:37:00 IST
        format!("{SYNTHETIC_SUSPECT_PHONE},9840000107,14-11-2025,14:32:00,130,OUT,{SYNTHETIC_SUSPECT_IMEI},{SYNTHETIC_SUSPECT_IMSI},405-869-1001-31001,Adyar Chennai"),
        format!("{SYNTHETIC_SUSPECT_PHONE},9840000108,14-11-2025,15:50:00,70,OUT,{SYNTHETIC_SUSPECT_IMEI},{SYNTHETIC_SUSPECT_IMSI},405-869-1001-31001,Adyar Chennai"),
        format!("{SYNTHETIC_SUSPECT_PHONE},9840000109,14-11-2025,17:05:00,55,OUT,{SYNTHETIC_SUSPECT_IMEI},{SYNTHETIC_SUSPECT_IMSI},405-869-1001-31001,Adyar Chennai"),
        format!("{SYNTHETIC_SUSPECT_PHONE},9840000110,14-11-2025,20:10:00,90,OUT,{SYNTHETIC_SUSPECT_IMEI},{SYNTHETIC_SUSPECT_IMSI},405-869-1001-31001,Adyar Chennai"),
        // Day 6 (15-11-2025): 2 calls
        format!("{SYNTHETIC_SUSPECT_PHONE},{SYNTHETIC_ASSOCIATE_PHONE},15-11-2025,11:00:00,100,OUT,{SYNTHETIC_SUSPECT_IMEI},{SYNTHETIC_SUSPECT_IMSI},405-869-1001-31001,Adyar Chennai"),
        format!("{SYNTHETIC_SUSPECT_PHONE},9840000103,15-11-2025,16:30:00,40,OUT,{SYNTHETIC_SUSPECT_IMEI},{SYNTHETIC_SUSPECT_IMSI},405-869-1001-31001,Adyar Chennai"),
        // Exact duplicate of first data row (row 26)
        format!("+91 {SYNTHETIC_SUSPECT_PHONE},{SYNTHETIC_ASSOCIATE_PHONE},10-11-2025,10:15:00,120,OUT,{SYNTHETIC_SUSPECT_IMEI},{SYNTHETIC_SUSPECT_IMSI},405-869-1001-31001,Adyar Chennai"),
        // Malformed row 1 (bad timestamp)
        format!("{SYNTHETIC_SUSPECT_PHONE},9840000111,99-99-2025,25:99:00,60,OUT,{SYNTHETIC_SUSPECT_IMEI},{SYNTHETIC_SUSPECT_IMSI},405-869-1001-31001,Adyar Chennai"),
        // Malformed row 2 (negative duration)
        format!("{SYNTHETIC_SUSPECT_PHONE},9840000112,15-11-2025,12:00:00,-45,OUT,{SYNTHETIC_SUSPECT_IMEI},{SYNTHETIC_SUSPECT_IMSI},405-869-1001-31001,Adyar Chennai"),
        // Malformed row 3 (missing called number)
        format!("{SYNTHETIC_SUSPECT_PHONE},,15-11-2025,13:00:00,30,OUT,{SYNTHETIC_SUSPECT_IMEI},{SYNTHETIC_SUSPECT_IMSI},405-869-1001-31001,Adyar Chennai"),
    ];

    std::fs::write(path, lines.join("\n") + "\n")?;
    Ok(())
}

fn write_airtel_cdr_xlsx(path: &Path) -> AppResult<()> {
    let mut wb = Workbook::new();
    let ws = wb.add_worksheet();
    ws.set_name("Airtel_CDR").map_err(xlsx_err)?;

    // 3 metadata rows (rows 1..=3)
    ws.write_string(0, 0, "Bharti Airtel Limited - Synthetic CDR Report")
        .map_err(xlsx_err)?;
    ws.write_string(1, 0, "LSA: Chennai & Tamil Nadu")
        .map_err(xlsx_err)?;
    ws.write_string(2, 0, "Case Ref: Cr.No. 42/2025")
        .map_err(xlsx_err)?;

    // Row 4 (0-indexed 3): header
    let headers = [
        "A Party",
        "B Party",
        "Date & Time",
        "Dur (s)",
        "Service Type",
        "Handset IMEI",
        "IMSI No",
        "CGI",
        "Site Name",
    ];
    for (c, h) in headers.iter().enumerate() {
        ws.write_string(3, c as u16, *h).map_err(xlsx_err)?;
    }

    let rows: Vec<[&str; 9]> = vec![
        [
            "+91-9840000102",
            SYNTHETIC_SUSPECT_PHONE,
            "14/11/2025 14:20:00",
            "155",
            "MOC",
            "861111111111114",
            "404400012345678",
            "404/40/1200/44001",
            "Nungambakkam Chennai",
        ],
        [
            "09840000102",
            "9840000120",
            "14/11/2025 03:05:00",
            "75",
            "MTC",
            "861111111111114",
            "404400012345678",
            "404-40-1200-44001",
            "Nungambakkam Chennai",
        ],
        // Duplicate of row 5
        [
            "+91-9840000102",
            SYNTHETIC_SUSPECT_PHONE,
            "14/11/2025 14:20:00",
            "155",
            "MOC",
            "861111111111114",
            "404400012345678",
            "404/40/1200/44001",
            "Nungambakkam Chennai",
        ],
        // Malformed duration row
        [
            "9840000102",
            "9840000121",
            "14/11/2025 16:00:00",
            "NOT_A_DURATION",
            "MOC",
            "861111111111114",
            "404400012345678",
            "404-40-1200-44001",
            "Nungambakkam Chennai",
        ],
    ];

    for (idx, r) in rows.iter().enumerate() {
        let excel_row = 4 + idx as u32;
        for (c, val) in r.iter().enumerate() {
            ws.write_string(excel_row, c as u16, *val)
                .map_err(xlsx_err)?;
        }
    }

    wb.save(path).map_err(xlsx_err)?;
    Ok(())
}

fn write_vi_bsnl_cdr_csv(path: &Path) -> AppResult<()> {
    let content = format!(
        "Vodafone Idea / BSNL Synthetic Inter-Operator CDR\n\
         Circle: Tamil Nadu\n\
         MSISDN,Other Party,Call Start DateTime,Call Duration,Direction,IMEI,IMSI,Cell Tower ID,Location\n\
         919840000103,044-28154321,2025-11-14 10:30:00,190,OUTGOING,863333333333331,404430011223344,404-43-3301-8801,Anna Nagar Chennai\n\
         9840000103,1930,2025-11-14 10:45:00,45,OUTGOING,863333333333331,404800055667788,404-80-3302-8802,Egmore Chennai\n\
         VM-SBIUPI,{SYNTHETIC_SUSPECT_PHONE},2025-11-14 14:26:00,0,SMS-IN,,404800055667788,404-80-3302-8802,Egmore Chennai\n\
         9840000103,+1-415-555-0199,2025-11-14 19:15:00,65,OUTGOING,863333333333331,404430011223344,404-43-3301-8801,Anna Nagar Chennai\n\
         9840000103,9840000104,INVALID_TS,20,OUTGOING,863333333333331,404430011223344,404-43-3301-8801,Anna Nagar Chennai\n"
    );
    std::fs::write(path, content)?;
    Ok(())
}

fn write_dot_ipdr_case_a(path: &Path) -> AppResult<()> {
    let content = format!(
        "Department of Telecommunications (DoT) Revised IPDR Format 16.11.2021 - Synthetic\n\
         TSP: Reliance Jio Tamil Nadu\n\
         Subscriber ID,Private IP,Source Port,Public IP,NAT Port,Dest IP,Dest Port,Session Start,Session End,Data Volume (KB),IMEI,Cell ID\n\
         +91{SYNTHETIC_SUSPECT_PHONE},49.37.210.10,49152,,,104.21.44.80,443,14-11-2025 14:10:00,14-11-2025 14:20:00,512,{SYNTHETIC_SUSPECT_IMEI},405-869-1001-31001\n\
         +91{SYNTHETIC_SUSPECT_PHONE},100.64.12.34,54321,{SYNTHETIC_SHARED_PUBLIC_IP},44321,185.199.108.153,443,14-11-2025 14:22:00,14-11-2025 14:40:00,2048,{SYNTHETIC_SUSPECT_IMEI},405-869-1001-31001\n\
         {SYNTHETIC_ASSOCIATE_PHONE},100.64.12.99,55001,{SYNTHETIC_SHARED_PUBLIC_IP},45001,185.199.108.153,443,14-11-2025 14:24:00,14-11-2025 14:35:00,1024,861111111111114,404-40-1200-44001\n\
         {SYNTHETIC_SUSPECT_PHONE},2405:201:e012:1a2b::10,60010,,,2606:4700:4700::1111,443,14-11-2025 15:00:00,14-11-2025 15:10:00,256,{SYNTHETIC_SUSPECT_IMEI},405-869-1001-31001\n\
         {SYNTHETIC_SUSPECT_PHONE},fd00:10:20::10,60020,2405:201:e012:9999::1,50020,2606:4700:4700::1001,443,14-11-2025 15:15:00,14-11-2025 15:25:00,768,{SYNTHETIC_SUSPECT_IMEI},405-869-1001-31001\n\
         +91{SYNTHETIC_SUSPECT_PHONE},100.64.12.34,54321,{SYNTHETIC_SHARED_PUBLIC_IP},44321,185.199.108.153,443,14-11-2025 14:22:00,14-11-2025 14:40:00,2048,{SYNTHETIC_SUSPECT_IMEI},405-869-1001-31001\n\
         {SYNTHETIC_SUSPECT_PHONE},999.999.1.1,54321,{SYNTHETIC_SHARED_PUBLIC_IP},44321,185.199.108.153,443,14-11-2025 16:00:00,14-11-2025 16:05:00,128,{SYNTHETIC_SUSPECT_IMEI},405-869-1001-31001\n"
    );
    std::fs::write(path, content)?;
    Ok(())
}

fn write_caf_csv(path: &Path) -> AppResult<()> {
    let content = format!(
        "Synthetic Telecom CAF Extract - Tamil Nadu LSA\n\
         Phone Number,Subscriber Name,Father/Spouse Name,Date of Birth,Address,ID Type,ID Number,SIM ICCID,IMEI at Activation,Activation Date,Operator,Circle\n\
         +91-{SYNTHETIC_SUSPECT_PHONE},Karthik Subramanian,Subramanian V,12-04-1991,\"No. 14 Synthetic Test Street, Adyar, Chennai 600020\",AADHAAR_MASKED,XXXX-XXXX-4101,8991869012345678901,{SYNTHETIC_SUSPECT_IMEI},15-03-2023,Jio,Tamil Nadu\n\
         {SYNTHETIC_ASSOCIATE_PHONE},Meenakshi Sundaram,Sundaram R,22-08-1988,\"No. 88 Synthetic Avenue, T Nagar, Chennai 600017\",VOTER_ID_SYNTH,TN01SYN9988,8991404012345678902,861111111111114,01-06-2022,Airtel,Chennai\n\
         ,Invalid Blank Phone Row,Unknown,01-01-1990,Unknown,NONE,,8991869000000000000,,01-01-2024,Jio,Tamil Nadu\n"
    );
    std::fs::write(path, content)?;
    Ok(())
}

fn write_caf_xlsx(path: &Path) -> AppResult<()> {
    let mut wb = Workbook::new();
    let ws = wb.add_worksheet();
    ws.set_name("CAF_Data").map_err(xlsx_err)?;

    let headers = [
        "MSISDN",
        "Customer Name",
        "Father/Husband Name",
        "DOB",
        "Permanent Address",
        "POI Type",
        "POI Number",
        "ICCID",
        "IMEI",
        "Date of Activation",
        "TSP",
        "LSA",
    ];
    for (c, h) in headers.iter().enumerate() {
        ws.write_string(0, c as u16, *h).map_err(xlsx_err)?;
    }
    let row1 = [
        "9840000103",
        "Senthil Murugan",
        "Murugan K",
        "05-07-1990",
        "No. 7 Synthetic Cross Road, Anna Nagar, Chennai 600040",
        "DRIVING_LICENCE_SYNTH",
        "TN09SYN20201122",
        "8991404312345678903",
        "863333333333331",
        "10-09-2021",
        "Vi",
        "Tamil Nadu",
    ];
    for (c, v) in row1.iter().enumerate() {
        ws.write_string(1, c as u16, *v).map_err(xlsx_err)?;
    }

    wb.save(path).map_err(xlsx_err)?;
    Ok(())
}

fn write_caf_pdf(path: &Path) -> AppResult<()> {
    let page1 = vec![
        "CUSTOMER APPLICATION FORM (CAF) - SYNTHETIC TEST RECORD".to_string(),
        "Operator: Reliance Jio".to_string(),
        "Circle: Tamil Nadu".to_string(),
        format!("Mobile Number: +91-{SYNTHETIC_SUSPECT_PHONE}"),
        "Subscriber Name: Karthik Subramanian".to_string(),
        "Father/Spouse Name: Subramanian V".to_string(),
        "Date of Birth: 12-04-1991".to_string(),
        "Address: No. 14 Synthetic Test Street, Adyar, Chennai 600020".to_string(),
        "ID Type: AADHAAR_MASKED".to_string(),
        "ID Number: XXXX-XXXX-4101".to_string(),
        "SIM ICCID: 8991869012345678901".to_string(),
        format!("IMEI at Activation: {SYNTHETIC_SUSPECT_IMEI}"),
        "Activation Date: 15-03-2023".to_string(),
    ];
    write_text_pdf(path, &[page1])
}

fn write_sbi_bank_case_a(path: &Path) -> AppResult<()> {
    let content = format!(
        "State Bank of India - Synthetic Account Statement\n\
         Account Number: {SYNTHETIC_SUSPECT_ACCOUNT}\n\
         Branch: Adyar, Chennai (IFSC: SBIN0001115)\n\
         Txn Date,Description,Ref No./Cheque No.,Debit,Credit,Balance\n\
         14-11-2025 14:25:00,\"UPI/CR/432198765432/{SYNTHETIC_SUSPECT_PHONE}@ybl/KARTHIK SUBRAMANIAN/IP {SYNTHETIC_SHARED_PUBLIC_IP}\",432198765432,,\"1,00,000.00\",\"1,25,000.00\"\n\
         14-11-2025 14:37:00,\"IMPS/P2A/432198765499/ARUN MULE ACCT/HDFC\",432198765499,\"85,000.00\",,\"40,000.00\"\n\
         14-11-2025 16:00:00,\"NEFT/SBINH25318009876/PRIYA TRADERS/ICIC\",SBINH25318009876,\"50,000.00\",,\"90,000.00\"\n\
         15-11-2025 11:10:00,\"ATM/WDL/CHENNAI ADYAR\",ATM991122,\"Rs. 10,000.00\",,\"80,000.00\"\n\
         14-11-2025 14:25:00,\"UPI/CR/432198765432/{SYNTHETIC_SUSPECT_PHONE}@ybl/KARTHIK SUBRAMANIAN/IP {SYNTHETIC_SHARED_PUBLIC_IP}\",432198765432,,\"1,00,000.00\",\"1,25,000.00\"\n\
         BAD_DATE,\"CORRUPTED ROW EXAMPLE\",REF000,NOT_A_NUMBER,,\"80,000.00\"\n"
    );
    std::fs::write(path, content)?;
    Ok(())
}

fn write_hdfc_bank_xlsx(path: &Path) -> AppResult<()> {
    let mut wb = Workbook::new();
    let ws = wb.add_worksheet();
    ws.set_name("HDFC_Statement").map_err(xlsx_err)?;

    ws.write_string(0, 0, "HDFC Bank Limited - Synthetic Statement")
        .map_err(xlsx_err)?;
    ws.write_string(1, 0, "Account No: 50100456789012")
        .map_err(xlsx_err)?;

    let headers = [
        "Date",
        "Narration",
        "Ref No",
        "Amount",
        "Dr/Cr",
        "Closing Balance",
    ];
    for (c, h) in headers.iter().enumerate() {
        ws.write_string(2, c as u16, *h).map_err(xlsx_err)?;
    }

    let rows: Vec<[&str; 6]> = vec![
        [
            "14/11/2025 14:40:00",
            "IMPS/CR/432198765499/KARTHIK SUBRAMANIAN/SBIN",
            "432198765499",
            "85,000.00",
            "CR",
            "95,000.00",
        ],
        [
            "14/11/2025 14:55:00",
            "UPI/DR/432199001122/velu.agent@okaxis/TRANSFER",
            "432199001122",
            "INR 70,000.00",
            "DR",
            "25,000.00",
        ],
        [
            "15/11/2025 09:00:00",
            "POS/ECOM/SYNTHETIC MERCHANT",
            "POS882211",
            "1,250.50",
            "INVALID_DC",
            "23,749.50",
        ],
    ];

    for (idx, r) in rows.iter().enumerate() {
        let excel_row = 3 + idx as u32;
        for (c, v) in r.iter().enumerate() {
            ws.write_string(excel_row, c as u16, *v).map_err(xlsx_err)?;
        }
    }

    wb.save(path).map_err(xlsx_err)?;
    Ok(())
}

fn write_icici_bank_pdf(path: &Path) -> AppResult<()> {
    let page1 = vec![
        "ICICI Bank Limited - Synthetic Statement of Account".to_string(),
        "Account Number: 000901234567".to_string(),
        "Date | Narration | Type | Amount | Balance".to_string(),
        format!(
            "14-11-2025 15:10:00 | UPI/CR/432155551111/{SYNTHETIC_SUSPECT_PHONE}@okicici/SETTLEMENT | CR | 20,000.00 | 75,000.00"
        ),
        "14-11-2025 15:28:00 | NEFT/ICICH25318004411/CHENNAI ELECTRONICS | DR | 15,000.00 | 60,000.00".to_string(),
    ];
    write_text_pdf(path, &[page1])
}

fn write_bad_headers_csv(path: &Path) -> AppResult<()> {
    let content = "ArbitraryColA,ArbitraryColB,ArbitraryColC\nval1,val2,val3\nval4,val5,val6\n";
    std::fs::write(path, content)?;
    Ok(())
}

fn xlsx_err(e: rust_xlsxwriter::XlsxError) -> AppError {
    AppError::new(
        ErrorCode::InternalError,
        format!("XLSX generation failed: {e}"),
    )
}

/// Generate a deterministic 100,000-row synthetic Jio-style CDR CSV file
/// for the mandatory release-mode performance benchmark (`benchmarks/cdr-100k-benchmark-report.md`).
///
/// Layout:
/// - 4 metadata header rows + 1 column header row (lines 1..=5)
/// - 100,000 data rows (lines 6..=100,005):
///   - 99,950 valid rows (including 500 exact duplicates)
///   - 50 intentional malformed rows (invalid timestamp / negative duration)
pub fn generate_100k_cdr_csv(path: &Path) -> AppResult<BenchmarkDatasetMeta> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let file = File::create(path)?;
    let mut w = BufWriter::with_capacity(256 * 1024, file);

    writeln!(
        w,
        "Reliance Jio Infocomm Ltd - Synthetic 100k Benchmark CDR"
    )?;
    writeln!(w, "Circle: Tamil Nadu (Chennai LSA)")?;
    writeln!(w, "Case Reference: Cr.No. 999/2025 (Benchmark)")?;
    writeln!(w, "Generated: 16-11-2025 00:00:00 IST")?;
    writeln!(
        w,
        "Calling Party,Called Party,Call Date,Call Time,Duration(Sec),Call Type,IMEI,IMSI,First Cell ID,Tower Location"
    )?;

    const TOTAL_ROWS: usize = 100_000;
    const MALFORMED_EVERY: usize = 2_000; // 100_000 / 2_000 = 50 malformed rows
    const DUP_COUNT: usize = 500;

    let call_types = ["OUT", "IN", "SMS_OUT", "SMS_IN", "OUT", "IN", "OUT", "CF"];
    let towers = [
        ("405-869-1001-31001", "Adyar Chennai"),
        ("405-869-1001-31002", "T Nagar Chennai"),
        ("405-869-1001-31003", "Velachery Chennai"),
        ("405-869-1001-31004", "Guindy Chennai"),
        ("405-869-1001-31005", "Anna Nagar Chennai"),
    ];

    let mut valid_count = 0usize;
    let mut rejected_count = 0usize;
    let mut duplicate_count = 0usize;

    for i in 0..TOTAL_ROWS {
        if i % MALFORMED_EVERY == MALFORMED_EVERY - 1 {
            // Intentional malformed row
            rejected_count += 1;
            if rejected_count % 2 == 0 {
                writeln!(
                    w,
                    "9840000101,9840000200,99-99-2025,12:00:00,45,OUT,{SYNTHETIC_SUSPECT_IMEI},{SYNTHETIC_SUSPECT_IMSI},405-869-1001-31001,Adyar Chennai"
                )?;
            } else {
                writeln!(
                    w,
                    "9840000101,9840000200,15-11-2025,12:00:00,-12,OUT,{SYNTHETIC_SUSPECT_IMEI},{SYNTHETIC_SUSPECT_IMSI},405-869-1001-31001,Adyar Chennai"
                )?;
            }
            continue;
        }

        // Exact duplicate rows for the last 500 non-malformed rows (mirroring row index `i - (TOTAL_ROWS - 1000)`)
        let row_idx = if i >= TOTAL_ROWS - DUP_COUNT - 1 && duplicate_count < DUP_COUNT {
            duplicate_count += 1;
            duplicate_count - 1
        } else {
            i
        };

        valid_count += 1;
        let caller_suffix = 100 + (row_idx % 250);
        let callee_suffix = 500 + ((row_idx * 7) % 900);
        let day = 1 + (row_idx % 28);
        let hour = (row_idx / 28) % 24;
        let minute = (row_idx / 672) % 60;
        let second = row_idx % 60;
        let duration = ((row_idx * 13) % 420) as u32;
        let ct = call_types[row_idx % call_types.len()];
        let (cgi, tower) = towers[row_idx % towers.len()];

        writeln!(
            w,
            "+91984000{:04},984001{:04},{:02}-11-2025,{:02}:{:02}:{:02},{duration},{ct},{SYNTHETIC_SUSPECT_IMEI},{SYNTHETIC_SUSPECT_IMSI},{cgi},{tower}",
            caller_suffix,
            callee_suffix,
            day,
            hour,
            minute,
            second,
        )?;
    }

    w.flush()?;

    Ok(BenchmarkDatasetMeta {
        file_path: path.to_path_buf(),
        total_data_rows: TOTAL_ROWS,
        expected_valid_rows: valid_count,
        expected_rejected_rows: rejected_count,
        expected_duplicate_rows: duplicate_count,
    })
}
