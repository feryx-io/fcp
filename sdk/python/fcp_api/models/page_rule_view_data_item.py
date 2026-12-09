from __future__ import annotations

from collections.abc import Mapping
from typing import Any, TypeVar, BinaryIO, TextIO, TYPE_CHECKING, Generator

from attrs import define as _attrs_define
from attrs import field as _attrs_field

from ..types import UNSET, Unset

from ..models.rule_action import RuleAction
from ..types import UNSET, Unset
from typing import cast






T = TypeVar("T", bound="PageRuleViewDataItem")



@_attrs_define
class PageRuleViewDataItem:
    """ An allow or deny rule.

        Attributes:
            id (str): `siprule-<uuid>`.
            network (str): An address or a network (CIDR).
            action (RuleAction): What an allow or deny rule does.
            created_at (str):
            active (bool): Whether it applies now.
            note (None | str | Unset):
            created_by (None | str | Unset):
            expires_at (None | str | Unset): RFC 3339; none is permanent.
            service (None | str | Unset): The service whose SIP port it is an access rule for (`sbc`,
                `call-manager`); none is a sign-in rule.
     """

    id: str
    network: str
    action: RuleAction
    created_at: str
    active: bool
    note: None | str | Unset = UNSET
    created_by: None | str | Unset = UNSET
    expires_at: None | str | Unset = UNSET
    service: None | str | Unset = UNSET
    additional_properties: dict[str, Any] = _attrs_field(init=False, factory=dict)





    def to_dict(self) -> dict[str, Any]:
        id = self.id

        network = self.network

        action = self.action.value

        created_at = self.created_at

        active = self.active

        note: None | str | Unset
        if isinstance(self.note, Unset):
            note = UNSET
        else:
            note = self.note

        created_by: None | str | Unset
        if isinstance(self.created_by, Unset):
            created_by = UNSET
        else:
            created_by = self.created_by

        expires_at: None | str | Unset
        if isinstance(self.expires_at, Unset):
            expires_at = UNSET
        else:
            expires_at = self.expires_at

        service: None | str | Unset
        if isinstance(self.service, Unset):
            service = UNSET
        else:
            service = self.service


        field_dict: dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update({
            "id": id,
            "network": network,
            "action": action,
            "created_at": created_at,
            "active": active,
        })
        if note is not UNSET:
            field_dict["note"] = note
        if created_by is not UNSET:
            field_dict["created_by"] = created_by
        if expires_at is not UNSET:
            field_dict["expires_at"] = expires_at
        if service is not UNSET:
            field_dict["service"] = service

        return field_dict



    @classmethod
    def from_dict(cls: type[T], src_dict: Mapping[str, Any]) -> T:
        d = dict(src_dict)
        id = d.pop("id")

        network = d.pop("network")

        action = RuleAction(d.pop("action"))




        created_at = d.pop("created_at")

        active = d.pop("active")

        def _parse_note(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        note = _parse_note(d.pop("note", UNSET))


        def _parse_created_by(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        created_by = _parse_created_by(d.pop("created_by", UNSET))


        def _parse_expires_at(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        expires_at = _parse_expires_at(d.pop("expires_at", UNSET))


        def _parse_service(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        service = _parse_service(d.pop("service", UNSET))


        page_rule_view_data_item = cls(
            id=id,
            network=network,
            action=action,
            created_at=created_at,
            active=active,
            note=note,
            created_by=created_by,
            expires_at=expires_at,
            service=service,
        )


        page_rule_view_data_item.additional_properties = d
        return page_rule_view_data_item

    @property
    def additional_keys(self) -> list[str]:
        return list(self.additional_properties.keys())

    def __getitem__(self, key: str) -> Any:
        return self.additional_properties[key]

    def __setitem__(self, key: str, value: Any) -> None:
        self.additional_properties[key] = value

    def __delitem__(self, key: str) -> None:
        del self.additional_properties[key]

    def __contains__(self, key: str) -> bool:
        return key in self.additional_properties
