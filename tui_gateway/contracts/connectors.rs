pub mod wire {
    use crate::contracts::base::{optional, required, wire_type, Shape::*};
    wire_type!(
        ConnectorAccountsParams,
        Object(
            &[
                optional("profile", &Union(&[Text, Null])),
                optional("connector", &Union(&[ConnectorKey, Null]))
            ],
            false
        )
    );
    wire_type!(
        ConnectorAccountRow,
        Object(
            &[
                required("connection_id", &Text),
                required("connector", &Text),
                required("status", &Named(&ConnectorAccountStatus::MODEL)),
                optional("status_reason", &Union(&[Text, Null])),
                required("label", &Text),
                optional("alias", &Union(&[Text, Null])),
                required("active", &Boolean),
                optional("disabled", &Boolean),
                required("created_at", &Text),
                required("updated_at", &Text)
            ],
            false
        )
    );
    wire_type!(
        ConnectorAccountsRemoveParams,
        Object(
            &[
                optional("profile", &Union(&[Text, Null])),
                required("connection_id", &BoundedText(1, usize::MAX))
            ],
            false
        )
    );
    wire_type!(
        ConnectorAccountsRemoveResult,
        Object(
            &[
                required("connection_id", &Text),
                required("connector", &Text),
                required("status", &Strings(&["removed"]))
            ],
            false
        )
    );
    wire_type!(
        ConnectorAccountsRenameParams,
        Object(
            &[
                optional("profile", &Union(&[Text, Null])),
                required("connection_id", &BoundedText(1, usize::MAX)),
                required("alias", &AccountAlias)
            ],
            false
        )
    );
    wire_type!(
        ConnectorAccountsResult,
        Object(
            &[required(
                "accounts",
                &List(&Named(&ConnectorAccountRow::MODEL), usize::MAX)
            )],
            false
        )
    );
    wire_type!(
        ConnectorPolicyGetResult,
        Object(
            &[
                required(
                    "layers",
                    &List(&Named(&ConnectorPolicyLayer::MODEL), usize::MAX)
                ),
                required(
                    "effective",
                    &Union(&[
                        Named(&ConnectorPolicyEffectiveUnrestricted::MODEL),
                        Named(&ConnectorPolicyEffectiveDenyAll::MODEL),
                        Named(&ConnectorPolicyEffectiveAllow::MODEL),
                        Named(&ConnectorPolicyEffectiveDeny::MODEL)
                    ])
                )
            ],
            false
        )
    );
    wire_type!(
        ConnectorPolicySetParams,
        Object(
            &[
                optional("profile", &Union(&[Text, Null])),
                required(
                    "change",
                    &Union(&[Named(&ToolsChange::MODEL), Named(&ConnectorChange::MODEL)])
                ),
                required("expected_revision", &Revision)
            ],
            false
        )
    );
    wire_type!(
        ConnectorPolicySetResult,
        Object(
            &[
                required("revision", &Text),
                required(
                    "effective",
                    &Union(&[
                        Named(&ConnectorPolicyEffectiveUnrestricted::MODEL),
                        Named(&ConnectorPolicyEffectiveDenyAll::MODEL),
                        Named(&ConnectorPolicyEffectiveAllow::MODEL),
                        Named(&ConnectorPolicyEffectiveDeny::MODEL)
                    ])
                )
            ],
            false
        )
    );
    wire_type!(
        ConnectorToolsParams,
        Object(
            &[
                optional("profile", &Union(&[Text, Null])),
                required("slug", &Text),
                optional("refresh", &Boolean)
            ],
            false
        )
    );
    wire_type!(
        ConnectorsCatalogResult,
        Object(
            &[required(
                "connectors",
                &List(&Named(&ConnectorCatalogRow::MODEL), usize::MAX)
            )],
            false
        )
    );
    wire_type!(
        ConnectorsConnectParams,
        Object(
            &[
                optional("profile", &Union(&[Text, Null])),
                required(
                    "owner",
                    &Union(&[
                        Named(&crate::contracts::common::wire::SessionOwner::MODEL),
                        Named(&crate::contracts::common::wire::AccountOwner::MODEL)
                    ])
                ),
                required("connectors", &NonEmptyList(&ConnectorKey)),
                optional("reconnect", &Boolean),
                optional("alias", &Union(&[AccountAlias, Null])),
                optional("connection_id", &Union(&[BoundedText(1, usize::MAX), Null]))
            ],
            false
        )
    );
    wire_type!(ConnectorsConnectResult,Object(&[required("op_id",&Text),required("seq",&Integer),required("deadline_at",&Number),required("settled",&Boolean),optional("settled_at",&Union(&[Number,Null])),optional("settled_by",&Union(&[Named(&crate::contracts::connectors_operation::wire::ConnectionSettleReason::MODEL),Null])),required("targets",&List(&Named(&crate::contracts::connectors_operation::wire::ConnectionOperationTarget::MODEL),usize::MAX)),optional("status",&Union(&[Strings(&["initiated","settled"]),Null])),optional("note",&Union(&[Text,Null]))],false));
    wire_type!(
        ConnectorsListParams,
        Object(
            &[
                optional("profile", &Union(&[Text, Null])),
                required(
                    "owner",
                    &Union(&[
                        Named(&crate::contracts::common::wire::SessionOwner::MODEL),
                        Named(&crate::contracts::common::wire::AccountOwner::MODEL)
                    ])
                )
            ],
            false
        )
    );
    wire_type!(
        ConnectorsListResult,
        Object(
            &[
                required("available", &Boolean),
                required(
                    "connectors",
                    &List(&Named(&ConnectorRow::MODEL), usize::MAX)
                ),
                optional("reason", &Null)
            ],
            false
        )
    );
    wire_type!(
        ConnectorToolsResult,
        Object(
            &[
                required("connector", &Text),
                required("toolkit_version", &Text),
                required("etag", &Text),
                required("fetched_at", &Number),
                required("source", &Named(&ConnectorToolsSource::MODEL)),
                required("stale", &Boolean),
                required("tools", &List(&Named(&ConnectorToolRow::MODEL), usize::MAX))
            ],
            false
        )
    );
    wire_type!(
        ConnectorAccountStatus,
        Strings(&["pending", "active", "failed", "expired", "revoked", "inactive"])
    );
    wire_type!(
        ConnectorPolicyLayer,
        Object(
            &[
                required("kind", &Named(&ConnectorPolicyLayerKind::MODEL)),
                required("revision", &Text),
                required(
                    "body",
                    &Union(&[
                        Named(&ConnectorPolicyUnrestrictedBody::MODEL),
                        Named(&ConnectorPolicyDenyAllBody::MODEL),
                        Named(&ConnectorPolicyAllowBody::MODEL),
                        Named(&ConnectorPolicyDenyBody::MODEL)
                    ])
                )
            ],
            false
        )
    );
    wire_type!(
        ConnectorCatalogRow,
        Object(
            &[
                required("description", &Text),
                required("slug", &Text),
                required("name", &Text),
                required("category", &Text),
                optional("logo_url", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        ConnectorChange,
        Object(
            &[
                required("type", &Strings(&["connector"])),
                required("connector", &Text),
                required("enabled", &Boolean)
            ],
            false
        )
    );
    wire_type!(
        ConnectorPolicyEffectiveAllow,
        Object(
            &[
                required("version", &One),
                required("revision", &Text),
                required("issued_at_ms", &Integer),
                required("mode", &Strings(&["allow"])),
                required("connectors", &List(&Text, usize::MAX)),
                required("tools", &Map(&List(&Text, usize::MAX), usize::MAX)),
                optional("tags", &Union(&[Named(&ConnectorPolicyTags::MODEL), Null]))
            ],
            false
        )
    );
    wire_type!(
        ConnectorPolicyEffectiveDeny,
        Object(
            &[
                required("version", &One),
                required("revision", &Text),
                required("issued_at_ms", &Integer),
                required("mode", &Strings(&["deny"])),
                required("disabled_connectors", &List(&Text, usize::MAX)),
                required("tools", &Map(&List(&Text, usize::MAX), usize::MAX)),
                optional("tags", &Union(&[Named(&ConnectorPolicyTags::MODEL), Null]))
            ],
            false
        )
    );
    wire_type!(
        ConnectorPolicyEffectiveDenyAll,
        Object(
            &[
                required("version", &One),
                required("revision", &Text),
                required("issued_at_ms", &Integer),
                required("mode", &Strings(&["deny-all"]))
            ],
            false
        )
    );
    wire_type!(
        ConnectorPolicyEffectiveUnrestricted,
        Object(
            &[
                required("version", &One),
                required("revision", &Text),
                required("issued_at_ms", &Integer),
                required("mode", &Strings(&["unrestricted"]))
            ],
            false
        )
    );
    wire_type!(
        ConnectorRow,
        Object(
            &[
                required("connector", &Text),
                required("enabled", &Boolean),
                required("connected", &Boolean),
                required(
                    "connection_status",
                    &Union(&[
                        Strings(&["pending", "active", "failed", "expired", "revoked", "inactive"]),
                        Null
                    ])
                ),
                required("status_reason", &Union(&[Text, Null])),
                required("gateway_disabled_tools", &List(&Text, usize::MAX))
            ],
            false
        )
    );
    wire_type!(
        ConnectorToolRow,
        Object(
            &[
                required("description", &Text),
                required("slug", &Text),
                required("name", &Text),
                required("facet", &Named(&ConnectorToolFacet::MODEL)),
                required("hints", &List(&Text, usize::MAX)),
                required("categories", &List(&Text, usize::MAX)),
                required("no_auth", &Boolean),
                required("deprecated", &Boolean)
            ],
            false
        )
    );
    wire_type!(
        ConnectorToolsSource,
        Strings(&["cache", "network", "revalidated"])
    );
    wire_type!(
        ToolsChange,
        Object(
            &[
                required("type", &Strings(&["tools"])),
                required("connector", &Text),
                required("disabled_tools", &List(&Text, 2000))
            ],
            false
        )
    );
    wire_type!(
        ConnectorPolicyAllowBody,
        Object(
            &[
                required("mode", &Strings(&["allow"])),
                required("connectors", &List(&Text, usize::MAX)),
                required("tools", &Map(&List(&Text, usize::MAX), usize::MAX)),
                optional("tags", &Union(&[Named(&ConnectorPolicyTags::MODEL), Null]))
            ],
            false
        )
    );
    wire_type!(
        ConnectorPolicyDenyAllBody,
        Object(&[required("mode", &Strings(&["deny-all"]))], false)
    );
    wire_type!(
        ConnectorPolicyDenyBody,
        Object(
            &[
                required("mode", &Strings(&["deny"])),
                required("disabled_connectors", &List(&Text, usize::MAX)),
                required("tools", &Map(&List(&Text, usize::MAX), usize::MAX)),
                optional("tags", &Union(&[Named(&ConnectorPolicyTags::MODEL), Null]))
            ],
            false
        )
    );
    wire_type!(
        ConnectorPolicyLayerKind,
        Strings(&["org", "role", "member"])
    );
    wire_type!(
        ConnectorPolicyUnrestrictedBody,
        Object(&[required("mode", &Strings(&["unrestricted"]))], false)
    );
    wire_type!(
        ConnectorPolicyTags,
        Object(
            &[
                optional("enable", &Union(&[List(&Text, usize::MAX), Null])),
                optional("disable", &Union(&[List(&Text, usize::MAX), Null]))
            ],
            false
        )
    );
    wire_type!(
        ConnectorToolFacet,
        Strings(&["read", "write", "destructive", "unclassified"])
    );
}
