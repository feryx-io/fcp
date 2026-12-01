from __future__ import annotations

from collections.abc import Mapping
from typing import Any, TypeVar, BinaryIO, TextIO, TYPE_CHECKING, Generator

from attrs import define as _attrs_define
from attrs import field as _attrs_field

from ..types import UNSET, Unset

from ..models.lockout_kind import LockoutKind
from ..types import UNSET, Unset
from typing import cast






T = TypeVar("T", bound="PageLockoutSummaryViewDataItem")



@_attrs_define
class PageLockoutSummaryViewDataItem:
    """ An account's, a name's or an address's lockouts taken together.

        Attributes:
            kind (LockoutKind): What a web sign-in lockout locked.
            subject (str): The name (lower-cased) or the address.
            times (int): How many times it was locked in the history kept (90 days).
            last_locked_at (str):
            source_ips (list[str]): Every address its failures came from.
            usernames (list[str]): For an address, every name it tried.
            tenant_id (None | str | Unset):
     """

    kind: LockoutKind
    subject: str
    times: int
    last_locked_at: str
    source_ips: list[str]
    usernames: list[str]
    tenant_id: None | str | Unset = UNSET
    additional_properties: dict[str, Any] = _attrs_field(init=False, factory=dict)





    def to_dict(self) -> dict[str, Any]:
        kind = self.kind.value

        subject = self.subject

        times = self.times

        last_locked_at = self.last_locked_at

        source_ips = self.source_ips



        usernames = self.usernames



        tenant_id: None | str | Unset
        if isinstance(self.tenant_id, Unset):
            tenant_id = UNSET
        else:
            tenant_id = self.tenant_id


        field_dict: dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update({
            "kind": kind,
            "subject": subject,
            "times": times,
            "last_locked_at": last_locked_at,
            "source_ips": source_ips,
            "usernames": usernames,
        })
        if tenant_id is not UNSET:
            field_dict["tenant_id"] = tenant_id

        return field_dict



    @classmethod
    def from_dict(cls: type[T], src_dict: Mapping[str, Any]) -> T:
        d = dict(src_dict)
        kind = LockoutKind(d.pop("kind"))




        subject = d.pop("subject")

        times = d.pop("times")

        last_locked_at = d.pop("last_locked_at")

        source_ips = cast(list[str], d.pop("source_ips"))


        usernames = cast(list[str], d.pop("usernames"))


        def _parse_tenant_id(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        tenant_id = _parse_tenant_id(d.pop("tenant_id", UNSET))


        page_lockout_summary_view_data_item = cls(
            kind=kind,
            subject=subject,
            times=times,
            last_locked_at=last_locked_at,
            source_ips=source_ips,
            usernames=usernames,
            tenant_id=tenant_id,
        )


        page_lockout_summary_view_data_item.additional_properties = d
        return page_lockout_summary_view_data_item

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
