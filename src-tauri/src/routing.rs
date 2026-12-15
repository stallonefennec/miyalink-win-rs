use std::net::{IpAddr, Ipv4Addr};

use crate::models::RoutingMode;

/// Curated China & domestic service domain suffixes routed directly in Smart mode.
const CN_DOMAIN_SUFFIXES: &[&str] = &[
    "cn",
    "xn--fiqs8s",
    "xn--fiqz9s",
    "baidu.com",
    "bdimg.com",
    "bdstatic.com",
    "bcebos.com",
    "qq.com",
    "qpic.cn",
    "qlogo.cn",
    "gtimg.com",
    "tencent.com",
    "myqcloud.com",
    "wechat.com",
    "weixin.qq.com",
    "taobao.com",
    "tmall.com",
    "alicdn.com",
    "aliyun.com",
    "aliyuncs.com",
    "alipay.com",
    "alipayobjects.com",
    "alibaba.com",
    "1688.com",
    "jd.com",
    "360buyimg.com",
    "bilibili.com",
    "hdslb.com",
    "bilivideo.com",
    "zhihu.com",
    "zhimg.com",
    "douyin.com",
    "douyinpic.com",
    "bytedance.com",
    "byteimg.com",
    "toutiao.com",
    "feishu.cn",
    "volces.com",
    "163.com",
    "126.com",
    "126.net",
    "netease.com",
    "weibo.com",
    "sina.com",
    "sinaimg.cn",
    "xiaomi.com",
    "mi.com",
    "miui.com",
    "huawei.com",
    "meituan.com",
    "dianping.com",
    "pinduoduo.com",
    "yangkeduo.com",
    "csdn.net",
    "gitee.com",
    "douban.com",
    "youku.com",
    "iqiyi.com",
    "amap.com",
    "ctrip.com",
    "dingtalk.com",
    "sohu.com",
    "kuaishou.com",
    "xiaohongshu.com",
    "xhscdn.com",
    "deepseek.com",
    "qwen.ai",
    "wps.com",
    "wps.cn",
    "bing.cn",
    "cn.bing.com",
    "msftconnecttest.com",
];

fn is_private_or_loopback_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            v4.is_loopback()
                || v4.is_private()
                || v4.is_link_local()
                || v4.is_broadcast()
                || v4.is_unspecified()
                || is_cgnat(v4)
        }
        IpAddr::V6(v6) => v6.is_loopback() || v6.is_unspecified() || ((v6.segments()[0] & 0xfe00) == 0xfc00),
    }
}

fn is_cgnat(v4: Ipv4Addr) -> bool {
    let o = v4.octets();
    o[0] == 100 && (64..=127).contains(&o[1])
}

/// Returns true if traffic to `host` should bypass the proxy and connect directly.
pub fn should_direct(host: &str, mode: RoutingMode) -> bool {
    let clean = host.trim().trim_matches(['[', ']']).trim_end_matches('.').to_ascii_lowercase();
    if clean.is_empty() || clean == "localhost" || clean.ends_with(".local") || clean.ends_with(".lan") {
        return true;
    }

    if let Ok(ip) = clean.parse::<IpAddr>() {
        if is_private_or_loopback_ip(ip) {
            return true;
        }
        return false;
    }

    if mode == RoutingMode::Global {
        return false;
    }

    // Smart split-routing mode: match exact domain or subdomain suffix
    for suffix in CN_DOMAIN_SUFFIXES {
        if clean == *suffix {
            return true;
        }
        if clean.len() > suffix.len()
            && clean.ends_with(suffix)
            && clean.as_bytes()[clean.len() - suffix.len() - 1] == b'.'
        {
            return true;
        }
    }

    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn smart_mode_routes_cn_direct_and_global_via_proxy() {
        assert!(should_direct("www.baidu.com", RoutingMode::Smart));
        assert!(should_direct("api.bilibili.com", RoutingMode::Smart));
        assert!(should_direct("tsinghua.edu.cn", RoutingMode::Smart));
        assert!(should_direct("127.0.0.1", RoutingMode::Smart));
        assert!(should_direct("192.168.1.1", RoutingMode::Smart));

        assert!(!should_direct("www.google.com", RoutingMode::Smart));
        assert!(!should_direct("github.com", RoutingMode::Smart));
        assert!(!should_direct("notbaidu.com", RoutingMode::Smart));
    }

    #[test]
    fn global_mode_proxies_cn_but_keeps_local_direct() {
        assert!(!should_direct("www.baidu.com", RoutingMode::Global));
        assert!(!should_direct("www.google.com", RoutingMode::Global));
        assert!(should_direct("localhost", RoutingMode::Global));
        assert!(should_direct("10.0.0.5", RoutingMode::Global));
    }
}
