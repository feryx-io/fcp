from __future__ import annotations

from collections.abc import Mapping
from typing import Any, TypeVar, BinaryIO, TextIO, TYPE_CHECKING, Generator

from attrs import define as _attrs_define
from attrs import field as _attrs_field

from ..types import UNSET, Unset

from ..models.block_reason import BlockReason
from ..types import UNSET, Unset
from typing import cast

if TYPE_CHECKING:
  from ..models.rule_cover import RuleCover





T = TypeVar("T", bound="PageBlockViewDataItem")



@_attrs_define
class PageBlockViewDataItem:
    """ A block, now or in the history.

        Attributes:
            id (str): `sipblk-<n>` for a recorded block; the address for one not recorded
                yet.
            source (str):
            usernames (list[str]): The distinct usernames tried, most recent last.
            until (str):
            repeat (int): Blocks of this source within the repeat window before this one; each
                doubled the block when escalating.
            reason (BlockReason): Why a node blocked a source.
            node (None | str | Unset): The node that made it (its service id), when recorded.
            site_id (None | str | Unset):
            failures (int | None | Unset):
            realm (None | str | Unset):
            blocked_at (None | str | Unset):
            secs_left (int | None | Unset): Seconds left, for a block running now.
            unblocked_at (None | str | Unset):
            unblocked_by (None | str | Unset):
            rule (None | RuleCover | Unset):
     """

    id: str
    source: str
    usernames: list[str]
    until: str
    repeat: int
    reason: BlockReason
    node: None | str | Unset = UNSET
    site_id: None | str | Unset = UNSET
    failures: int | None | Unset = UNSET
    realm: None | str | Unset = UNSET
    blocked_at: None | str | Unset = UNSET
    secs_left: int | None | Unset = UNSET
    unblocked_at: None | str | Unset = UNSET
    unblocked_by: None | str | Unset = UNSET
    rule: None | RuleCover | Unset = UNSET
    additional_properties: dict[str, Any] = _attrs_field(init=False, factory=dict)





    def to_dict(self) -> dict[str, Any]:
        from ..models.rule_cover import RuleCover # noqa: PLC0415
        id = self.id

        source = self.source

        usernames = self.usernames



        until = self.until

        repeat = self.repeat

        reason = self.reason.value

        node: None | str | Unset
        if isinstance(self.node, Unset):
            node = UNSET
        else:
            node = self.node

        site_id: None | str | Unset
        if isinstance(self.site_id, Unset):
            site_id = UNSET
        else:
            site_id = self.site_id

        failures: int | None | Unset
        if isinstance(self.failures, Unset):
            failures = UNSET
        else:
            failures = self.failures

        realm: None | str | Unset
        if isinstance(self.realm, Unset):
            realm = UNSET
        else:
            realm = self.realm

        blocked_at: None | str | Unset
        if isinstance(self.blocked_at, Unset):
            blocked_at = UNSET
        else:
            blocked_at = self.blocked_at

        secs_left: int | None | Unset
        if isinstance(self.secs_left, Unset):
            secs_left = UNSET
        else:
            secs_left = self.secs_left

        unblocked_at: None | str | Unset
        if isinstance(self.unblocked_at, Unset):
            unblocked_at = UNSET
        else:
            unblocked_at = self.unblocked_at

        unblocked_by: None | str | Unset
        if isinstance(self.unblocked_by, Unset):
            unblocked_by = UNSET
        else:
            unblocked_by = self.unblocked_by

        rule: dict[str, Any] | None | Unset
        if isinstance(self.rule, Unset):
            rule = UNSET
        elif isinstance(self.rule, RuleCover):
            rule = self.rule.to_dict()
        else:
            rule = self.rule


        field_dict: dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update({
            "id": id,
            "source": source,
            "usernames": usernames,
            "until": until,
            "repeat": repeat,
            "reason": reason,
        })
        if node is not UNSET:
            field_dict["node"] = node
        if site_id is not UNSET:
            field_dict["site_id"] = site_id
        if failures is not UNSET:
            field_dict["failures"] = failures
        if realm is not UNSET:
            field_dict["realm"] = realm
        if blocked_at is not UNSET:
            field_dict["blocked_at"] = blocked_at
        if secs_left is not UNSET:
            field_dict["secs_left"] = secs_left
        if unblocked_at is not UNSET:
            field_dict["unblocked_at"] = unblocked_at
        if unblocked_by is not UNSET:
            field_dict["unblocked_by"] = unblocked_by
        if rule is not UNSET:
            field_dict["rule"] = rule

        return field_dict



    @classmethod
    def from_dict(cls: type[T], src_dict: Mapping[str, Any]) -> T:
        from ..models.rule_cover import RuleCover # noqa: PLC0415
        d = dict(src_dict)
        id = d.pop("id")

        source = d.pop("source")

        usernames = cast(list[str], d.pop("usernames"))


        until = d.pop("until")

        repeat = d.pop("repeat")

        reason = BlockReason(d.pop("reason"))




        def _parse_node(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        node = _parse_node(d.pop("node", UNSET))


        def _parse_site_id(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        site_id = _parse_site_id(d.pop("site_id", UNSET))


        def _parse_failures(data: object) -> int | None | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(int | None | Unset, data)

        failures = _parse_failures(d.pop("failures", UNSET))


        def _parse_realm(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        realm = _parse_realm(d.pop("realm", UNSET))


        def _parse_blocked_at(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        blocked_at = _parse_blocked_at(d.pop("blocked_at", UNSET))


        def _parse_secs_left(data: object) -> int | None | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(int | None | Unset, data)

        secs_left = _parse_secs_left(d.pop("secs_left", UNSET))


        def _parse_unblocked_at(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        unblocked_at = _parse_unblocked_at(d.pop("unblocked_at", UNSET))


        def _parse_unblocked_by(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        unblocked_by = _parse_unblocked_by(d.pop("unblocked_by", UNSET))


        def _parse_rule(data: object) -> None | RuleCover | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            try:
                if not isinstance(data, dict):
                    raise TypeError()
                rule_type_0 = RuleCover.from_dict(data)



                return rule_type_0
            except (TypeError, ValueError, AttributeError, KeyError):
                pass
            return cast(None | RuleCover | Unset, data)

        rule = _parse_rule(d.pop("rule", UNSET))


        page_block_view_data_item = cls(
            id=id,
            source=source,
            usernames=usernames,
            until=until,
            repeat=repeat,
            reason=reason,
            node=node,
            site_id=site_id,
            failures=failures,
            realm=realm,
            blocked_at=blocked_at,
            secs_left=secs_left,
            unblocked_at=unblocked_at,
            unblocked_by=unblocked_by,
            rule=rule,
        )


        page_block_view_data_item.additional_properties = d
        return page_block_view_data_item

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
